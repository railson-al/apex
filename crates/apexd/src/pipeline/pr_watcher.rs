//! Acompanha PRs sem reservar vagas do scheduler de agentes.
use super::Daemon;
use apex_protocol::{PrDetail, TaskArtifact, TaskStage, TaskStatus};
use std::collections::BTreeMap;
use std::path::Path;

fn feedback(pr: &PrDetail, history: &[TaskArtifact]) -> Option<String> {
    let consumed = |reason: &str| {
        history
            .iter()
            .any(|a| a.kind == "pr_feedback" && a.content.contains(reason))
    };
    let mut reasons = Vec::new();
    if pr.mergeable == "CONFLICTING" {
        reasons.push(
            "Conflitos com a branch base: incorpore a base e resolva os conflitos sem force push."
                .to_string(),
        );
    }
    for check in &pr.checks {
        if matches!(
            check.conclusion.to_ascii_uppercase().as_str(),
            "FAILURE"
                | "FAILED"
                | "ERROR"
                | "TIMED_OUT"
                | "CANCELLED"
                | "ACTION_REQUIRED"
                | "STARTUP_FAILURE"
        ) {
            reasons.push(format!(
                "Check {}: {} {}",
                check.name, check.conclusion, check.url
            ));
        }
    }
    if pr.review_decision == "CHANGES_REQUESTED" {
        let mut latest = BTreeMap::new();
        for review in &pr.reviews {
            latest.insert(&review.author, review);
        }
        let mut found = false;
        for review in latest.values().filter(|r| r.state == "CHANGES_REQUESTED") {
            let reason = format!("Review {} de {}: {}", review.id, review.author, review.body);
            if !consumed(&reason) {
                reasons.push(reason);
            }
            found = true;
        }
        if !found {
            let reason = "GitHub indica alterações solicitadas. Consulte os reviews do PR.";
            if !consumed(reason) {
                reasons.push(reason.into());
            }
        }
    }
    if reasons.is_empty() {
        return None;
    }
    reasons.sort();
    reasons.dedup();
    Some(format!(
        "## Feedback do PR #{}\nHead: `{}`\n{}",
        pr.number,
        pr.head_oid,
        reasons.join("\n\n")
    ))
}

impl Daemon {
    pub(crate) fn start_pr_watcher(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(me.pipeline.tick.saturating_mul(2)).await;
                me.blocking(|d| d.poll_prs()).await;
            }
        });
    }

    fn poll_prs(&self) {
        let tasks = match self.store().list_tasks(None) {
            Ok(tasks) => tasks,
            Err(_) => return,
        };
        for task in tasks.into_iter().filter(|t| {
            t.pr_number.is_some()
                && ((t.stage == TaskStage::PullRequest && t.status == TaskStatus::WaitingHuman)
                    || (t.stage == TaskStage::Done
                        && t.pr_state.as_deref() == Some("MERGED")
                        && t.worktree_path.is_some()))
        }) {
            let Ok(project) = self.store().get_project(&task.project_id) else {
                continue;
            };
            let repo = Path::new(&project.path);
            let pr = match self
                .github
                .snapshot(repo, &task.pr_number.unwrap().to_string())
            {
                Ok(pr) => pr,
                Err(e) => {
                    tracing::warn!(task=%task.id,"não foi possível acompanhar PR: {e}");
                    continue;
                }
            };
            if task.branch.as_deref() != Some(pr.head_ref.as_str())
                || task.base_branch != pr.base_ref
            {
                continue;
            }
            let active = self.pipeline.lock();
            if active.contains_key(&task.id) {
                continue;
            }
            let Ok(cur) = self.store().get_task(&task.id) else {
                continue;
            };
            if cur.stage != task.stage || cur.status != task.status {
                continue;
            }
            let history = match self.store().list_artifacts(&task.id) {
                Ok(history) => history,
                Err(_) => continue,
            };
            let updated = match self.store().apply_pr_snapshot(
                &task.id,
                &pr,
                feedback(&pr, &history).as_deref(),
                None,
            ) {
                Ok(t) => t,
                Err(_) => continue,
            };
            self.emit_task(&updated);
            if updated.stage == TaskStage::Done && pr.state == "MERGED" {
                if let (Some(path), Some(branch)) = (&updated.worktree_path, &updated.branch) {
                    let result = apex_git::publication::cleanup(
                        repo,
                        Path::new(path),
                        branch,
                        &updated.base_branch,
                        &pr.head_oid,
                    );
                    let error = result.err().map(|e| e.to_string());
                    if let Ok(t) = self
                        .store()
                        .record_pr_cleanup(&task.id, path, error.as_deref())
                    {
                        self.emit_task(&t);
                    }
                }
            }
            drop(active);
            self.emit_pipeline_status();
            self.wake_scheduler();
        }
    }
}
