//! Pipeline de tasks: fila, vagas e etapas por agente.
//!
//! - `scheduler`: loop que pega tasks `queued` elegíveis e abre vagas (`max_concurrent`).
//! - `stages`: pesquisa/plano → aprovação → implementação/review → PR.
//! - `worktree`: branch e worktree da task (feito ao sair de `todo`).
//! - `prompts`: textos enviados aos agentes (funções puras).
//!
//! Os RPCs de aprovação, pedido de ajustes, cancelamento, retry e movimentação
//! ficam aqui e usam o mesmo lock do conjunto `active` que o scheduler, para que
//! as transições não se atropelem. Um worker só grava estado enquanto for o dono
//! da task (`token`); cancelar ou mover a task tira a posse.

mod pr_watcher;
mod prompts;
mod publication;
mod review;
mod scheduler;
mod stages;
mod worktree;

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use apex_protocol::{
    methods as m, PipelineStage, PipelineStatus, RpcError, Settings, Task, TaskStage, TaskStatus,
};

use crate::handlers::{core_err, invalid, Daemon};

pub(crate) use worktree::worktree_root;

/// Intervalo do tick de segurança do scheduler (além das notificações de `wake`).
pub(crate) const DEFAULT_TICK: Duration = Duration::from_secs(15);

/// Tempo máximo de uma etapa com agente; passado isso o turno é cancelado e a task vai
/// para `error` (senão um agente travado ocuparia uma vaga para sempre).
pub(crate) const DEFAULT_STAGE_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Por que uma etapa parou antes do fim.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A task foi cancelada ou movida: o worker sai sem gravar nada.
    Abandoned,
    /// Erro real: a task vai para `error` com esta mensagem.
    Failed(String),
}

pub(crate) type StepResult<T> = Result<T, Halt>;

pub(crate) fn fail<E: Display>(e: E) -> Halt {
    Halt::Failed(e.to_string())
}

/// Worker ativo de uma task.
#[derive(Debug)]
pub(crate) struct Run {
    /// Identifica este worker: um worker antigo nunca grava no estado de um novo.
    pub(crate) token: u64,
    /// Thread do turno em execução (para cancelar).
    pub(crate) thread_id: Option<String>,
}

/// task_id -> worker. As chaves formam o conjunto `active`.
pub(crate) type Active = HashMap<String, Run>;

pub(crate) struct Pipeline {
    pub(crate) active: Mutex<Active>,
    pub(crate) wake: tokio::sync::Notify,
    pub(crate) tick: Duration,
    pub(crate) stage_timeout: Duration,
    pub(crate) started: AtomicBool,
    pub(crate) tokens: AtomicU64,
}

impl Pipeline {
    pub(crate) fn new(tick: Duration) -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            wake: tokio::sync::Notify::new(),
            tick,
            stage_timeout: DEFAULT_STAGE_TIMEOUT,
            started: AtomicBool::new(false),
            tokens: AtomicU64::new(1),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn owns(active: &Active, task_id: &str, token: u64) -> bool {
    active.get(task_id).is_some_and(|r| r.token == token)
}

/// Raias que o usuário pode escolher manualmente (as demais são controladas pela pipeline).
fn is_free_lane(stage: TaskStage) -> bool {
    matches!(
        stage,
        TaskStage::Backlog | TaskStage::Todo | TaskStage::Done | TaskStage::Canceled
    )
}

/// Raias em que uma task pode estar em andamento (cancelável).
fn is_live(stage: TaskStage) -> bool {
    matches!(
        stage,
        TaskStage::Todo
            | TaskStage::Research
            | TaskStage::Planning
            | TaskStage::AwaitingApproval
            | TaskStage::Implementing
            | TaskStage::Review
            | TaskStage::PullRequest
    )
}

pub(crate) fn stage_label(stage: PipelineStage) -> &'static str {
    match stage {
        PipelineStage::Research => "Pesquisa",
        PipelineStage::Planning => "Planejamento",
        PipelineStage::Implementing => "Implementação",
        PipelineStage::Review => "Review",
    }
}

impl Daemon {
    /// Acorda o scheduler agora (criação, movimentação, aprovação, fim de etapa, settings).
    pub(crate) fn wake_scheduler(&self) {
        self.pipeline.wake.notify_one();
    }

    /// Esta execução ainda é a dona da task?
    pub(crate) fn owns_now(&self, task_id: &str, token: u64) -> bool {
        owns(&self.pipeline.lock(), task_id, token)
    }

    /// Roda `f` no pool bloqueante com uma cópia do daemon (SQLite/git são síncronos).
    pub(crate) async fn blocking<T, F>(&self, f: F) -> T
    where
        T: Send + 'static,
        F: FnOnce(&Daemon) -> T + Send + 'static,
    {
        let me = self.clone();
        tokio::task::spawn_blocking(move || f(&me))
            .await
            .expect("tarefa bloqueante da pipeline")
    }

    /// Situação do scheduler: vagas, tasks em execução e na fila.
    pub(crate) fn pipeline_status(&self) -> PipelineStatus {
        let max = self
            .store()
            .settings()
            .unwrap_or_else(|_| Settings::default())
            .pipeline
            .max_concurrent
            .max(1);
        let mut active: Vec<String> = self.pipeline.lock().keys().cloned().collect();
        active.sort();
        let queued = self
            .store()
            .list_queued_tasks()
            .map(|t| t.len())
            .unwrap_or(0);
        PipelineStatus {
            max_concurrent: max,
            running: active.len(),
            queued,
            active,
        }
    }

    /// Emite `pipeline.status`. Não chamar com o lock do conjunto ativo em mãos.
    pub(crate) fn emit_pipeline_status(&self) {
        let v = serde_json::to_value(self.pipeline_status()).unwrap_or_default();
        self.emit(m::EV_PIPELINE_STATUS, v);
    }

    /// Tira a task do conjunto ativo e cancela o turno em execução, se houver.
    fn detach_run(&self, active: &mut Active, task_id: &str) {
        if let Some(run) = active.remove(task_id) {
            if let Some(thread_id) = run.thread_id {
                self.cancel(&thread_id);
            }
        }
    }

    /// Para o worker da task (antes de apagar ou mover).
    pub(crate) fn stop_run(&self, task_id: &str) {
        let mut active = self.pipeline.lock();
        self.detach_run(&mut active, task_id);
        drop(active);
        self.emit_pipeline_status();
    }

    /// Emite o estado da task e acorda o scheduler, depois de uma ação do usuário.
    fn finish_control(&self, task: &Task) {
        self.emit_task(task);
        self.wake_scheduler();
        self.emit_pipeline_status();
    }

    /// Aprovação do plano: `awaiting_approval` → `implementing`/`queued`.
    pub(crate) fn task_approve(&self, id: &str) -> Result<Task, RpcError> {
        let active = self.pipeline.lock();
        let cur = self.store().get_task(id).map_err(core_err)?;
        if cur.stage != TaskStage::AwaitingApproval {
            return Err(invalid("task não está aguardando aprovação"));
        }
        let t = self
            .store()
            .set_task_stage_status(id, TaskStage::Implementing, TaskStatus::Queued, None)
            .map_err(core_err)?;
        let _ = self
            .store()
            .add_task_event(id, "approved", "plano aprovado");
        drop(active);
        self.finish_control(&t);
        Ok(t)
    }

    /// Pedido de ajustes: grava o feedback e replaneja (`planning`/`queued`).
    pub(crate) fn task_request_changes(&self, id: &str, feedback: &str) -> Result<Task, RpcError> {
        let feedback = feedback.trim();
        if feedback.is_empty() {
            return Err(invalid("feedback obrigatório"));
        }
        let active = self.pipeline.lock();
        let cur = self.store().get_task(id).map_err(core_err)?;
        if cur.stage != TaskStage::AwaitingApproval {
            return Err(invalid("task não está aguardando aprovação"));
        }
        self.store()
            .add_artifact(id, TaskStage::Planning, "feedback", feedback, None)
            .map_err(core_err)?;
        let t = self
            .store()
            .set_task_stage_status(id, TaskStage::Planning, TaskStatus::Queued, None)
            .map_err(core_err)?;
        let _ = self
            .store()
            .add_task_event(id, "changes_requested", "ajustes pedidos ao plano");
        drop(active);
        self.finish_control(&t);
        Ok(t)
    }

    /// Cancela a execução (se houver) e leva a task para `canceled`/`idle`.
    /// A worktree é preservada.
    pub(crate) fn task_cancel(&self, id: &str) -> Result<Task, RpcError> {
        let mut active = self.pipeline.lock();
        let cur = self.store().get_task(id).map_err(core_err)?;
        if !is_live(cur.stage) {
            return Err(invalid("task não está em andamento"));
        }
        self.detach_run(&mut active, id);
        let t = self
            .store()
            .set_task_stage_status(id, TaskStage::Canceled, TaskStatus::Idle, None)
            .map_err(core_err)?;
        let _ = self
            .store()
            .add_task_event(id, "canceled", "cancelada pelo usuário");
        drop(active);
        self.finish_control(&t);
        Ok(t)
    }

    /// Retry de erro repete a etapa; review bloqueado reinicia a implementação.
    pub(crate) fn task_retry(&self, id: &str) -> Result<Task, RpcError> {
        let active = self.pipeline.lock();
        let t = self.store().retry_task(id).map_err(core_err)?;
        drop(active);
        self.finish_control(&t);
        Ok(t)
    }

    /// Movimentação manual. Raias controladas pela pipeline só aceitam reordenação
    /// dentro da própria raia. Sair da raia de uma task em execução cancela a execução.
    pub(crate) fn task_move(
        &self,
        id: &str,
        stage: TaskStage,
        before_id: Option<&str>,
    ) -> Result<Task, RpcError> {
        let mut active = self.pipeline.lock();
        let cur = self.store().get_task(id).map_err(core_err)?;
        let same_lane = cur.stage == stage;
        if !same_lane && !is_free_lane(stage) {
            return Err(invalid("etapa controlada pela pipeline"));
        }
        let t = self
            .store()
            .move_task(id, stage, before_id)
            .map_err(core_err)?;
        if !same_lane {
            // o estado já foi trocado pelo move; o worker, sem posse, não grava mais nada
            self.detach_run(&mut active, id);
        }
        drop(active);
        self.finish_control(&t);
        // O move renumera também os vizinhos, inclusive de outros projetos.
        for other in self.store().list_tasks(None).map_err(core_err)? {
            if other.id != t.id && (other.stage == cur.stage || other.stage == stage) {
                self.emit_task(&other);
            }
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_manual_lanes_are_free() {
        for s in [
            TaskStage::Backlog,
            TaskStage::Todo,
            TaskStage::Done,
            TaskStage::Canceled,
        ] {
            assert!(is_free_lane(s));
        }
        for s in [
            TaskStage::Research,
            TaskStage::Planning,
            TaskStage::AwaitingApproval,
            TaskStage::Implementing,
            TaskStage::Review,
            TaskStage::PullRequest,
        ] {
            assert!(!is_free_lane(s), "{s:?}");
        }
    }

    #[test]
    fn owner_is_only_the_current_token() {
        let mut a: Active = HashMap::new();
        a.insert(
            "t".into(),
            Run {
                token: 2,
                thread_id: None,
            },
        );
        assert!(owns(&a, "t", 2));
        assert!(!owns(&a, "t", 1), "worker antigo não tem posse");
        assert!(!owns(&a, "outra", 2));
    }
}
