//! Where a new thread works: the project folder, on the branch the user picked, or a
//! worktree of its own that starts from a base branch. Board tasks make their worktree the
//! same way (`make_worktree`), so the setting for the base covers both.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Engine, Inner};
use crate::error::{Error, Result};
use crate::git;
use crate::model::*;

/// Counts the fetches the core runs. A fetch moves `refs/remotes/origin/<branch>`, which the
/// board's watch would take for an agent pushing to the default branch: it asks whether one
/// ran, or was running, between its two looks.
#[derive(Default)]
pub(crate) struct Fetches {
    started: AtomicU64,
    finished: AtomicU64,
}

/// A fetch is running while this lives.
pub(crate) struct FetchGuard<'a>(&'a Fetches);

impl Drop for FetchGuard<'_> {
    fn drop(&mut self) {
        self.0.finished.fetch_add(1, Ordering::SeqCst);
    }
}

/// What `Fetches::mark` says at one moment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FetchMark {
    started: u64,
    finished: u64,
}

impl FetchMark {
    /// No fetch was running at `self`, and none started or ended up to `later`.
    pub fn undisturbed_until(self, later: Self) -> bool {
        self.started == self.finished && self == later
    }
}

impl Fetches {
    pub fn begin(&self) -> FetchGuard<'_> {
        self.started.fetch_add(1, Ordering::SeqCst);
        FetchGuard(self)
    }

    /// `finished` is read first: a fetch that ends between the two reads then shows as
    /// running, never as not started.
    pub fn mark(&self) -> FetchMark {
        let finished = self.finished.load(Ordering::SeqCst);
        let started = self.started.load(Ordering::SeqCst);
        FetchMark { started, finished }
    }
}

/// A worktree just made, with the branch it started from.
pub(crate) struct MadeWorktree {
    pub worktree: git::Worktree,
    pub base: BaseRef,
}

impl Inner {
    /// The one gate of a project's folder. Whoever starts an agent turn in the folder, and
    /// whoever switches its branch, holds it while the state they look at is being changed.
    pub fn folder_gate(&self, project: &ProjectId) -> Arc<tokio::sync::Mutex<()>> {
        self.st()
            .folders
            .entry(project.clone())
            .or_default()
            .clone()
    }

    /// What the settings say, or what the caller named.
    async fn resolve_base(&self, repo: &Path, want: Option<BaseRef>) -> Result<BaseRef> {
        if let Some(base) = want {
            return Ok(base);
        }
        let setting = self.st().settings.worktree_base;
        let default = git::default_branch(repo).await?;
        Ok(match setting {
            WorktreeBase::RemoteDefault if git::has_origin(repo).await? => {
                BaseRef::Remote { name: default }
            }
            // No remote at all: the local branch is all there is.
            _ => BaseRef::Local { name: default },
        })
    }

    /// Makes the worktree and its `apex/` branch. A remote base is fetched first and never
    /// replaced by an older ref when that fails.
    pub async fn make_worktree(
        &self,
        project: &Project,
        title: &str,
        thread: &ThreadId,
        want: Option<BaseRef>,
    ) -> Result<MadeWorktree> {
        let base = self.resolve_base(&project.path, want).await?;
        if let BaseRef::Remote { name } = &base {
            if !git::has_origin(&project.path).await? {
                return Err(Error::Invalid(
                    "this project has no remote called origin".into(),
                ));
            }
            let _running = self.fetches.begin();
            git::fetch_base(&project.path, name).await?;
        }
        let worktree = git::create(&project.path, &self.data_dir, title, thread, &base).await?;
        Ok(MadeWorktree { worktree, base })
    }

    /// The title of a thread that works in the project folder and has a turn running or
    /// about to start there.
    fn folder_user(&self, project: &ProjectId) -> Option<String> {
        self.st()
            .threads
            .values()
            .filter(|rt| {
                &rt.thread.project_id == project
                    && rt.thread.stage.is_none()
                    && rt.thread.worktree.is_none()
            })
            .find(|rt| rt.busy || matches!(rt.thread.status, Status::Running | Status::Queued))
            .map(|rt| rt.thread.title.clone())
    }
}

impl Engine {
    /// Branches of the project for the new-thread bar. No network, and no need to trust the
    /// project: it only reads.
    pub async fn list_branches(&self, project_id: ProjectId) -> Result<Branches> {
        let project = self.inner.open_project(&project_id)?;
        git::list_branches(&project.path).await
    }

    /// Puts the project folder on `branch`. The caller holds the folder gate. Nothing is
    /// forced or stashed: git refuses by itself when a change would be lost.
    pub(crate) async fn switch_folder(&self, project: &Project, branch: &str) -> Result<()> {
        let current = git::current_branch_name(&project.path).await?;
        if current.as_deref() == Some(branch) {
            return Ok(());
        }
        if let Some(title) = self.inner.folder_user(&project.id) {
            let name = if title.is_empty() {
                "A thread"
            } else {
                title.as_str()
            };
            return Err(Error::FolderBusy(format!(
                "{name} is working in the project folder: wait for it to finish, or stop it, \
                 before switching to {branch}"
            )));
        }
        git::switch_branch(&project.path, branch).await
    }

    /// Takes back a thread that was added and could not be started.
    pub(crate) async fn discard_new_thread(&self, tid: &ThreadId) {
        let inner = &self.inner;
        if let Err(e) = inner.store.delete_thread(tid).await {
            tracing::warn!(error = %e, "could not delete a thread that failed to start");
        }
        inner.st().threads.remove(tid);
        inner.emit(Event::ThreadRemoved {
            thread_id: tid.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_that_ran_or_is_running_disturbs_a_watch() {
        let fetches = Fetches::default();
        let quiet = fetches.mark();
        assert!(quiet.undisturbed_until(fetches.mark()));
        // One that starts and ends between the two looks.
        drop(fetches.begin());
        assert!(!quiet.undisturbed_until(fetches.mark()));
        // One that is running at the first look, even if nothing changes after.
        let running = fetches.begin();
        let during = fetches.mark();
        assert!(!during.undisturbed_until(fetches.mark()));
        drop(running);
        assert!(!during.undisturbed_until(fetches.mark()));
        // Quiet again from here on.
        let later = fetches.mark();
        assert!(later.undisturbed_until(fetches.mark()));
    }
}
