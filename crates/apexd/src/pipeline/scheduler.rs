//! Scheduler: pega tasks `queued` elegíveis e abre vagas (`max_concurrent`).

use std::sync::atomic::Ordering;

use apex_protocol::{TaskStage, TaskStatus};

use super::{Daemon, Run};

/// Etapas executáveis; PR publicado aguardando humano não ocupa vaga.
fn is_eligible(stage: TaskStage) -> bool {
    matches!(
        stage,
        TaskStage::Todo
            | TaskStage::Research
            | TaskStage::Planning
            | TaskStage::Implementing
            | TaskStage::Review
            | TaskStage::PullRequest
    )
}

impl Daemon {
    /// Inicia o loop do scheduler. Chamar uma vez, com runtime tokio ativo
    /// (chamadas repetidas não fazem nada). Acorda por `wake` e por tick.
    pub fn start_pipeline(&self) {
        if self.pipeline.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.start_pr_watcher();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let claimed = me.blocking(|d| d.claim_tasks()).await;
                for (id, token) in claimed {
                    me.spawn_worker(id, token);
                }
                tokio::select! {
                    _ = me.pipeline.wake.notified() => {}
                    _ = tokio::time::sleep(me.pipeline.tick) => {}
                }
            }
        });
    }

    /// Reserva vagas livres para as próximas tasks elegíveis da fila, na ordem do
    /// scheduler (prioridade, posição, criação). Marca a task como `running`.
    pub(crate) fn claim_tasks(&self) -> Vec<(String, u64)> {
        let store = self.store();
        let max = store
            .settings()
            .unwrap_or_default()
            .pipeline
            .max_concurrent
            .max(1) as usize;
        let mut claimed = vec![];
        {
            let mut active = self.pipeline.lock();
            if active.len() < max {
                match store.list_queued_tasks() {
                    Ok(queued) => {
                        for t in queued {
                            if active.len() >= max {
                                break;
                            }
                            if active.contains_key(&t.id) || !is_eligible(t.stage) {
                                continue;
                            }
                            let token = self.pipeline.tokens.fetch_add(1, Ordering::SeqCst);
                            match store.set_task_stage_status(
                                &t.id,
                                t.stage,
                                TaskStatus::Running,
                                None,
                            ) {
                                Ok(task) => {
                                    self.emit_task(&task);
                                    active.insert(
                                        t.id.clone(),
                                        Run {
                                            token,
                                            thread_id: None,
                                        },
                                    );
                                    claimed.push((t.id, token));
                                }
                                Err(e) => {
                                    tracing::warn!(task = %t.id, "não foi possível iniciar a task: {e}");
                                }
                            }
                        }
                    }
                    Err(e) => tracing::warn!("fila da pipeline indisponível: {e}"),
                }
            }
        }
        if !claimed.is_empty() {
            self.emit_pipeline_status();
        }
        claimed
    }

    /// Roda o driver da task numa tarefa própria. Ao terminar (ou se o driver
    /// entrar em pânico), libera a vaga, emite `pipeline.status` e acorda o scheduler.
    pub(crate) fn spawn_worker(&self, task_id: String, token: u64) {
        let me = self.clone();
        tokio::spawn(async move {
            let runner = me.clone();
            let id = task_id.clone();
            if let Err(e) = tokio::spawn(async move { runner.run_task(id, token).await }).await {
                let msg = format!("falha interna da pipeline: {e}");
                let id = task_id.clone();
                me.blocking(move |d| d.fail_current(&id, token, &msg)).await;
            }
            let id = task_id.clone();
            me.blocking(move |d| d.release_worker(&id, token)).await;
            me.blocking(|d| d.emit_pipeline_status()).await;
            me.wake_scheduler();
        });
    }

    /// Remove a task do conjunto ativo, se o worker ainda for o dono.
    pub(crate) fn release_worker(&self, task_id: &str, token: u64) {
        let mut active = self.pipeline.lock();
        if active.get(task_id).is_some_and(|r| r.token == token) {
            active.remove(task_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stages_with_handlers_are_eligible() {
        assert!(is_eligible(TaskStage::Todo));
        assert!(is_eligible(TaskStage::Research));
        assert!(is_eligible(TaskStage::Planning));
        assert!(is_eligible(TaskStage::Implementing));
        assert!(is_eligible(TaskStage::Review));
        assert!(is_eligible(TaskStage::PullRequest));
        assert!(!is_eligible(TaskStage::Backlog));
    }
}
