use super::{fail, owns, Daemon, Halt, StepResult};
use apex_protocol::{Task, TaskStage, TaskStatus};
use std::path::Path;

impl Daemon {
    pub(crate) async fn step_publish(&self, task: &Task, token: u64) -> StepResult<bool> {
        let task = task.clone();
        self.blocking(move |d| d.publish_owned(&task, token))
            .await?;
        Ok(false)
    }

    fn publishing_owned(&self, id: &str, token: u64) -> StepResult<()> {
        let active = self.pipeline.lock();
        let task = self.store().get_task(id).map_err(fail)?;
        if !owns(&active, id, token)
            || task.stage != TaskStage::PullRequest
            || task.status != TaskStatus::Running
        {
            return Err(Halt::Abandoned);
        }
        Ok(())
    }

    fn publish_owned(&self, task: &Task, token: u64) -> StepResult<()> {
        let project = self.store().get_project(&task.project_id).map_err(fail)?;
        let branch = task
            .branch
            .as_deref()
            .ok_or_else(|| fail("branch da task ausente"))?;
        let path = task
            .worktree_path
            .as_deref()
            .ok_or_else(|| fail("worktree da task ausente"))?;
        let wt = Path::new(path);
        let repo = Path::new(&project.path);
        self.publishing_owned(&task.id, token)?;
        apex_git::publication::validate_worktree(repo, wt, branch, &task.base_branch)
            .map_err(fail)?;
        let existing = self
            .github
            .find(wt, branch, &task.base_branch)
            .map_err(fail)?;
        if existing.as_ref().is_some_and(|p| p.state != "OPEN") {
            return Err(fail(
                "PR da branch já está fechado ou mesclado; intervenção humana necessária",
            ));
        }
        self.publishing_owned(&task.id, token)?;
        let (head, created) = apex_git::publication::commit_changes(
            wt,
            &format!("feat: {} (task #{})", task.title, task.number),
        )
        .map_err(fail)?;
        if created {
            self.store()
                .add_task_event(&task.id, "commit_created", &format!("Commit {head}"))
                .map_err(fail)?;
        }
        if !apex_git::publication::has_changes(wt, &task.base_branch).map_err(fail)? {
            return Err(fail(
                "Não há alterações para publicar em relação à branch base",
            ));
        }
        self.publishing_owned(&task.id, token)?;
        apex_git::publication::push(wt, branch).map_err(fail)?;
        self.store()
            .add_task_event(
                &task.id,
                "branch_pushed",
                &format!("Branch {branch} enviada para origin"),
            )
            .map_err(fail)?;
        self.publishing_owned(&task.id, token)?;
        let implementation = self
            .store()
            .latest_artifact(&task.id, "implementation")
            .map_err(fail)?;
        let review = self
            .store()
            .latest_artifact(&task.id, "review")
            .map_err(fail)?;
        let body=format!("## Resumo\n{}\n\n## Demanda\n{}\n\n## Alterações e testes reportados\n{}\n\n## Review e observações\n{}\n\nTask #{} · branch `{branch}`\n",task.title,task.description,
            implementation.as_ref().map(|a|a.content.as_str()).unwrap_or("Sem resumo registrado."),
            review.as_ref().map(|a|a.content.as_str()).unwrap_or("Sem review registrado."),task.number);
        let pr = match existing {
            Some(pr) => self
                .github
                .snapshot(wt, &pr.number.to_string())
                .map_err(fail)?,
            None => self
                .github
                .create(wt, branch, &task.base_branch, &task.title, &body)
                .map_err(fail)?,
        };
        if pr.head_ref != branch || pr.base_ref != task.base_branch {
            return Err(fail("PR retornado não corresponde às branches da task"));
        }
        if !pr.head_oid.is_empty() && pr.head_oid != head {
            return Err(fail(
                "Head do PR difere do commit publicado; tente novamente para reconciliar o vínculo",
            ));
        }
        let active = self.pipeline.lock();
        if !owns(&active, &task.id, token) {
            return Err(Halt::Abandoned);
        }
        let task = self
            .store()
            .apply_pr_snapshot(&task.id, &pr, None, Some(&body))
            .map_err(fail)?;
        drop(active);
        self.emit_task(&task);
        Ok(())
    }
}
