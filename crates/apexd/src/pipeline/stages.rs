//! Driver de uma task: laço de etapas dentro da mesma vaga do scheduler.
//! Pesquisa/plano → aprovação humana → implementação/review → PR.

use std::path::Path;

use apex_protocol::{
    parse_stage_configs, resolve_stage, Message, PermissionMode, PipelineStage, Project,
    ResolvedStage, Role, RunOptions, Settings, Task, TaskAttachment, TaskStage, TaskStatus,
};
use tokio::sync::oneshot;

use super::prompts::{self, Demand, PlanInputs};
use super::review::parse_review;
use super::{fail, owns, stage_label, Daemon, Halt, StepResult};
use crate::handlers::TurnOutcome;

/// Configuração resolvida de uma etapa: Task > Projeto > Global > padrões.
pub(crate) fn resolve_for_task(
    task: &Task,
    project: &Project,
    settings: &Settings,
    stage: PipelineStage,
) -> ResolvedStage {
    let task_cfg = task
        .agent_config
        .as_ref()
        .map(parse_stage_configs)
        .unwrap_or_default();
    let project_cfg = project.pipeline_config.clone().unwrap_or_default();
    resolve_stage(
        stage,
        &task_cfg,
        &project_cfg,
        settings,
        project.default_agent,
    )
}

/// Caminho do anexo relativo à worktree (cópia feita por `prepare_worktree`).
fn attachment_rel_path(a: &TaskAttachment) -> String {
    let file = Path::new(&a.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| a.name.clone());
    format!(".apex/attachments/{file}")
}

/// Demanda para os prompts a partir da task e do projeto.
pub(crate) fn demand_of(task: &Task, project: &Project) -> Demand {
    Demand {
        project_name: project.name.clone(),
        number: task.number,
        title: task.title.clone(),
        description: task.description.clone(),
        priority: task.priority,
        base_branch: task.base_branch.clone(),
        branch: task.branch.clone().unwrap_or_default(),
        attachments: task.attachments.iter().map(attachment_rel_path).collect(),
    }
}

/// Mensagem do último erro registrado no turno (`Erro: ...`), se houver.
pub(crate) fn last_error_message(msgs: &[Message]) -> Option<String> {
    msgs.iter()
        .rev()
        .filter(|m| m.role == Role::System)
        .find_map(|m| {
            m.content
                .strip_prefix("Erro: ")
                .map(|s| s.trim().to_string())
        })
}

/// Dados de uma etapa já preparada: thread criada e prompt montado.
pub(crate) struct StagePlan {
    thread_id: String,
    prompt: String,
    options: RunOptions,
}

impl Daemon {
    /// Leva a task adiante dentro da vaga já reservada, até a etapa de aprovação
    /// ou até falhar/ser abandonada. Quem chama libera a vaga ao final.
    pub(crate) async fn run_task(&self, task_id: String, token: u64) {
        loop {
            let id = task_id.clone();
            let Some(task) = self.blocking(move |d| d.load_owned(&id, token)).await else {
                return;
            };
            let step = match task.stage {
                TaskStage::Todo => self.step_worktree(&task, token).await,
                TaskStage::Research => self.step_agent(&task, token, PipelineStage::Research).await,
                TaskStage::Planning => self.step_agent(&task, token, PipelineStage::Planning).await,
                TaskStage::Implementing => {
                    self.step_agent(&task, token, PipelineStage::Implementing)
                        .await
                }
                TaskStage::Review => self.step_agent(&task, token, PipelineStage::Review).await,
                TaskStage::PullRequest => self.step_publish(&task, token).await,
                _ => return,
            };
            match step {
                Ok(true) => continue,
                Ok(false) | Err(Halt::Abandoned) => return,
                Err(Halt::Failed(msg)) => {
                    let id = task_id.clone();
                    self.blocking(move |d| d.fail_current(&id, token, &msg))
                        .await;
                    return;
                }
            }
        }
    }

    /// Carrega a task se este worker ainda for o dono dela.
    pub(crate) fn load_owned(&self, task_id: &str, token: u64) -> Option<Task> {
        if !self.owns_now(task_id, token) {
            return None;
        }
        self.store().get_task(task_id).ok()
    }

    /// `todo` → `research`: prepara a worktree. Retorna `true` para seguir no laço.
    async fn step_worktree(&self, task: &Task, token: u64) -> StepResult<bool> {
        let t = task.clone();
        self.blocking(move |d| d.prepare_worktree(&t, token))
            .await?;
        let id = task.id.clone();
        self.blocking(move |d| {
            d.transition(
                &id,
                token,
                (TaskStage::Todo, TaskStatus::Running),
                (TaskStage::Research, TaskStatus::Running),
                None,
            )
        })
        .await?;
        Ok(true)
    }

    /// Roda uma etapa com agente; devolve se o worker deve seguir na mesma vaga.
    async fn step_agent(&self, task: &Task, token: u64, stage: PipelineStage) -> StepResult<bool> {
        let id = task.id.clone();
        let plan = self
            .blocking(move |d| d.prepare_stage(&id, token, stage))
            .await?;
        let id = task.id.clone();
        let thread_id = plan.thread_id.clone();
        let mut rx = self
            .blocking(move |d| d.start_stage_turn(&id, token, &plan))
            .await?;
        let limit = self.pipeline.stage_timeout;
        let outcome = match tokio::time::timeout(limit, &mut rx).await {
            Ok(r) => r.unwrap_or(TurnOutcome {
                failed: true,
                text: String::new(),
            }),
            Err(_) => {
                // agente travado: cancela o turno (mata o processo) e falha a etapa
                self.cancel(&thread_id);
                let _ = tokio::time::timeout(std::time::Duration::from_secs(10), rx).await;
                return Err(Halt::Failed(format!(
                    "a etapa excedeu o limite de {} min e foi cancelada",
                    limit.as_secs().div_ceil(60)
                )));
            }
        };
        let id = task.id.clone();
        let keep_running = self
            .blocking(move |d| d.finish_stage(&id, token, stage, &thread_id, outcome))
            .await?;

        if matches!(stage, PipelineStage::Implementing | PipelineStage::Review) {
            return Ok(keep_running);
        }

        let id = task.id.clone();
        match stage {
            PipelineStage::Planning => {
                self.blocking(move |d| {
                    d.transition(
                        &id,
                        token,
                        (TaskStage::Planning, TaskStatus::Running),
                        (TaskStage::AwaitingApproval, TaskStatus::WaitingHuman),
                        None,
                    )
                })
                .await?;
                Ok(false)
            }
            PipelineStage::Research => {
                self.blocking(move |d| {
                    d.transition(
                        &id,
                        token,
                        (TaskStage::Research, TaskStatus::Running),
                        (TaskStage::Planning, TaskStatus::Running),
                        None,
                    )
                })
                .await?;
                Ok(true)
            }
            PipelineStage::Implementing | PipelineStage::Review => unreachable!(),
        }
    }

    /// Cria a thread da etapa e monta o prompt. Falhas aqui são erros da etapa.
    fn prepare_stage(
        &self,
        task_id: &str,
        token: u64,
        stage: PipelineStage,
    ) -> StepResult<StagePlan> {
        let active = self.pipeline.lock();
        if !owns(&active, task_id, token) {
            return Err(Halt::Abandoned);
        }
        let store = self.store();
        let task = store.get_task(task_id).map_err(fail)?;
        let project = store.get_project(&task.project_id).map_err(fail)?;
        let settings = store.settings().map_err(fail)?;
        let mut resolved = resolve_for_task(&task, &project, &settings, stage);
        if stage == PipelineStage::Review {
            resolved.options.permission_mode = Some(PermissionMode::Plan);
        }
        let worktree = task
            .worktree_path
            .clone()
            .ok_or_else(|| Halt::Failed("worktree da task ausente".into()))?;
        let demand = demand_of(&task, &project);
        let prompt = match stage {
            PipelineStage::Planning => {
                let research = store
                    .latest_artifact(task_id, "research")
                    .map_err(fail)?
                    .ok_or_else(|| Halt::Failed("resultado da pesquisa ausente".into()))?;
                let plan = store.latest_artifact(task_id, "plan").map_err(fail)?;
                let feedback = store.latest_artifact(task_id, "feedback").map_err(fail)?;
                prompts::planning_prompt(
                    &demand,
                    &PlanInputs {
                        research: &research.content,
                        previous_plan: plan.as_ref().map(|a| a.content.as_str()),
                        feedback: feedback.as_ref().map(|a| a.content.as_str()),
                    },
                )
            }
            PipelineStage::Research => prompts::research_prompt(&demand),
            PipelineStage::Implementing | PipelineStage::Review => {
                if !Path::new(&worktree).is_dir() {
                    return Err(Halt::Failed("worktree da task não encontrada".into()));
                }
                let plan = store
                    .latest_artifact(task_id, "plan")
                    .map_err(fail)?
                    .ok_or_else(|| Halt::Failed("plano aprovado ausente".into()))?;
                match stage {
                    PipelineStage::Implementing => {
                        let research = store.latest_artifact(task_id, "research").map_err(fail)?;
                        let review = store.latest_artifact(task_id, "review").map_err(fail)?;
                        let mut prompt = prompts::implementation_prompt(
                            &demand,
                            research
                                .as_ref()
                                .map(|a| a.content.as_str())
                                .unwrap_or("(sem pesquisa)"),
                            &plan.content,
                            review.as_ref().map(|a| a.content.as_str()),
                        );
                        if let Some(feedback) = store
                            .latest_artifact(task_id, "pr_feedback")
                            .map_err(fail)?
                        {
                            prompt.push_str(&format!("\n{}\n\nCorrija o feedback do PR e execute os testes pertinentes.\n\
                                Se houver conflitos com a base, pode fazer fetch e merge --no-commit da base\n\
                                nesta worktree; resolva e faça stage dos arquivos resolvidos.\n\
                                Não troque de branch, não faça commit, rebase, push ou force push.\n",feedback.content));
                        }
                        prompt
                    }
                    PipelineStage::Review => {
                        let implementation = store
                            .latest_artifact(task_id, "implementation")
                            .map_err(fail)?
                            .ok_or_else(|| {
                                Halt::Failed("resultado da implementação ausente".into())
                            })?;
                        prompts::review_prompt(&demand, &plan.content, &implementation.content)
                    }
                    _ => unreachable!(),
                }
            }
        };
        let label = stage_label(stage);
        let thread = store
            .create_task_thread(
                &project.id,
                task_id,
                stage.task_stage(),
                &worktree,
                resolved.agent,
                Some(&format!("#{} {label}", task.number)),
            )
            .map_err(fail)?;
        let model = resolved
            .options
            .model
            .as_deref()
            .map(|m| format!(" ({m})"))
            .unwrap_or_default();
        let _ = store.add_task_event(
            task_id,
            "stage_started",
            &format!(
                "Etapa {label} iniciada com {}{model}",
                resolved.agent.as_str()
            ),
        );
        Ok(StagePlan {
            thread_id: thread.id,
            prompt,
            options: resolved.options,
        })
    }

    /// Registra a thread como a execução atual (para cancelar) e envia o prompt.
    fn start_stage_turn(
        &self,
        task_id: &str,
        token: u64,
        plan: &StagePlan,
    ) -> StepResult<oneshot::Receiver<TurnOutcome>> {
        {
            let mut active = self.pipeline.lock();
            match active.get_mut(task_id) {
                Some(run) if run.token == token => {
                    run.thread_id = Some(plan.thread_id.clone());
                }
                _ => return Err(Halt::Abandoned),
            }
        }
        let (_, rx) = self
            .start_turn_with_outcome(&plan.thread_id, &plan.prompt, &plan.options)
            .map_err(|e| Halt::Failed(e.message))?;
        // cancelado entre o registro e o envio: para o turno que acabou de começar
        if !self.owns_now(task_id, token) {
            self.cancel(&plan.thread_id);
            return Err(Halt::Abandoned);
        }
        Ok(rx)
    }

    /// Grava o artefato da etapa (ou devolve o erro). Só age se ainda for o dono.
    fn finish_stage(
        &self,
        task_id: &str,
        token: u64,
        stage: PipelineStage,
        thread_id: &str,
        outcome: TurnOutcome,
    ) -> StepResult<bool> {
        let active = self.pipeline.lock();
        if !owns(&active, task_id, token) {
            return Err(Halt::Abandoned);
        }
        let text = outcome.text.trim();
        if outcome.failed || text.is_empty() {
            let fallback = if outcome.failed {
                "o agente falhou"
            } else {
                "o agente não devolveu resposta"
            };
            let msg = self
                .store()
                .messages(thread_id)
                .ok()
                .as_deref()
                .and_then(last_error_message)
                .unwrap_or_else(|| fallback.to_string());
            return Err(Halt::Failed(msg));
        }
        if matches!(stage, PipelineStage::Implementing | PipelineStage::Review) {
            let review = if stage == PipelineStage::Review {
                Some(parse_review(text).map_err(Halt::Failed)?)
            } else {
                None
            };
            let max = self
                .store()
                .settings()
                .map_err(fail)?
                .pipeline
                .max_review_attempts;
            let task = self
                .store()
                .complete_development_stage(task_id, thread_id, text, review.as_ref(), max)
                .map_err(fail)?;
            drop(active);
            self.emit_task(&task);
            return Ok(task.status == TaskStatus::Running);
        }
        let (task_stage, kind) = match stage {
            PipelineStage::Planning => (TaskStage::Planning, "plan"),
            PipelineStage::Research => (TaskStage::Research, "research"),
            PipelineStage::Implementing | PipelineStage::Review => unreachable!(),
        };
        let art = self
            .store()
            .add_artifact(task_id, task_stage, kind, text, Some(thread_id))
            .map_err(fail)?;
        let _ = self.store().add_task_event(
            task_id,
            "stage_finished",
            &format!("Etapa {} concluída (v{})", stage_label(stage), art.version),
        );
        Ok(true)
    }

    /// Troca de etapa/status se este worker ainda for o dono e o estado for o esperado.
    /// Se a task já mudou por outra ação (status diferente de `running`), abandona.
    pub(crate) fn transition(
        &self,
        task_id: &str,
        token: u64,
        expect: (TaskStage, TaskStatus),
        to: (TaskStage, TaskStatus),
        error: Option<&str>,
    ) -> StepResult<Task> {
        let active = self.pipeline.lock();
        if !owns(&active, task_id, token) {
            return Err(Halt::Abandoned);
        }
        let cur = self.store().get_task(task_id).map_err(fail)?;
        if cur.status != TaskStatus::Running {
            return Err(Halt::Abandoned);
        }
        if (cur.stage, cur.status) != expect {
            return Err(Halt::Failed(format!(
                "estado inesperado: {}/{}",
                cur.stage.as_str(),
                cur.status.as_str()
            )));
        }
        let t = self
            .store()
            .set_task_stage_status(task_id, to.0, to.1, error)
            .map_err(fail)?;
        drop(active);
        self.emit_task(&t);
        Ok(t)
    }

    /// Leva a task para `error` com a mensagem. Só age se ainda for o dono e a task
    /// ainda estiver `running` (uma ação do usuário já a teria tirado de `running`).
    pub(crate) fn fail_current(&self, task_id: &str, token: u64, msg: &str) {
        let active = self.pipeline.lock();
        if !owns(&active, task_id, token) {
            return;
        }
        let Ok(cur) = self.store().get_task(task_id) else {
            return;
        };
        if cur.status != TaskStatus::Running {
            return;
        }
        let res =
            self.store()
                .set_task_stage_status(task_id, cur.stage, TaskStatus::Error, Some(msg));
        let _ = self.store().add_task_event(task_id, "stage_failed", msg);
        drop(active);
        if let Ok(t) = res {
            self.emit_task(&t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_protocol::{AgentKind, StageConfig, StageConfigs, TaskPriority};
    use serde_json::json;
    use std::collections::HashMap;

    fn cfg(agent: Option<AgentKind>, model: Option<&str>) -> StageConfig {
        StageConfig {
            agent,
            model: model.map(str::to_string),
            ..Default::default()
        }
    }

    fn task_with(agent_config: Option<serde_json::Value>) -> Task {
        Task {
            usage: Default::default(),
            pr_summary: None,
            id: "t".into(),
            number: 1,
            project_id: "p".into(),
            title: "x".into(),
            description: String::new(),
            base_branch: "main".into(),
            priority: TaskPriority::Medium,
            stage: TaskStage::Research,
            status: TaskStatus::Running,
            queue_pos: 0,
            branch: None,
            worktree_path: None,
            agent_config,
            review_attempts: 0,
            pr_number: None,
            pr_url: None,
            pr_state: None,
            error: None,
            created_at: 0,
            updated_at: 0,
            attachments: vec![],
        }
    }

    fn project(cfg: Option<StageConfigs>, agent: Option<AgentKind>) -> Project {
        Project {
            id: "p".into(),
            name: "app".into(),
            path: "/tmp/app".into(),
            created_at: 0,
            icon: None,
            color: None,
            default_agent: agent,
            pipeline_config: cfg,
        }
    }

    #[test]
    fn config_resolves_task_then_project_then_global_then_defaults() {
        let mut global = Settings {
            default_agent: AgentKind::Claude,
            ..Settings::default()
        };
        global.pipeline.stages = HashMap::from([(
            PipelineStage::Research,
            cfg(Some(AgentKind::Opencode), Some("global-model")),
        )]);
        let proj = project(
            Some(HashMap::from([(
                PipelineStage::Research,
                cfg(Some(AgentKind::Codex), Some("project-model")),
            )])),
            Some(AgentKind::Gemini),
        );

        // task define o agente: vence projeto e global; modelo cai no projeto
        let t = task_with(Some(json!({"research": {"agent": "gemini"}})));
        let r = resolve_for_task(&t, &proj, &global, PipelineStage::Research);
        assert_eq!(r.agent, AgentKind::Gemini);
        assert_eq!(r.options.model.as_deref(), Some("project-model"));

        // sem config na task: agente do projeto
        let t = task_with(None);
        let r = resolve_for_task(&t, &proj, &global, PipelineStage::Research);
        assert_eq!(r.agent, AgentKind::Codex);

        // sem config na task nem no projeto: global
        let p2 = project(None, None);
        let r = resolve_for_task(&t, &p2, &global, PipelineStage::Research);
        assert_eq!(r.agent, AgentKind::Opencode);
        assert_eq!(r.options.model.as_deref(), Some("global-model"));
        assert_eq!(
            r.options.permission_mode,
            Some(apex_protocol::PermissionMode::Plan)
        );

        // nada configurado: padrão global do app, modo de pesquisa = plan
        let r = resolve_for_task(&t, &p2, &Settings::default(), PipelineStage::Planning);
        assert_eq!(r.agent, AgentKind::Claude);
        assert_eq!(r.options.model, None);
    }

    #[test]
    fn invalid_task_config_is_ignored() {
        let t = task_with(Some(json!("lixo")));
        let p = project(None, Some(AgentKind::Gemini));
        let r = resolve_for_task(&t, &p, &Settings::default(), PipelineStage::Research);
        assert_eq!(r.agent, AgentKind::Gemini);
    }

    #[test]
    fn last_error_is_the_latest_error_message() {
        let msg = |role, content: &str| Message {
            id: "m".into(),
            thread_id: "th".into(),
            role,
            content: content.into(),
            created_at: 0,
        };
        let msgs = vec![
            msg(Role::System, "Erro: primeiro"),
            msg(Role::Assistant, "texto"),
            msg(Role::System, "Erro: segundo"),
        ];
        assert_eq!(last_error_message(&msgs).as_deref(), Some("segundo"));
        assert_eq!(last_error_message(&msgs[1..2]), None);
    }

    #[test]
    fn attachment_paths_are_relative_to_worktree() {
        let a = TaskAttachment {
            id: "a1".into(),
            task_id: "t".into(),
            name: "print.png".into(),
            mime: "image/png".into(),
            size: 1,
            path: "/data/attachments/t/a1-print.png".into(),
            created_at: 0,
        };
        assert_eq!(attachment_rel_path(&a), ".apex/attachments/a1-print.png");
    }
}
