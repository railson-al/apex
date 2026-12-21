//! What the right-hand panel needs: Git, files, the pull request, the terminal and the
//! watcher of the open thread. Everything acts in the thread's own folder, never in a path
//! the caller names outside it. A loose thread's folder is the project folder; a task's is
//! its worktree, and a task without one (not started, or the folder is gone) has none: it
//! never works in the user's own checkout.

use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use super::{Engine, Inner};
use crate::error::{Error, Result};
use crate::files::{self, Watcher};
use crate::git::{self, CommitOutcome, RemoveOutcome};
use crate::model::*;
use crate::terminal::{Terminal, TerminalEvent};

/// Terminal output leaves in chunks of at most this many bytes...
const CHUNK: usize = 16 * 1024;
/// ...and at most this often per terminal, so a flood cannot crowd the event channel.
const COALESCE: Duration = Duration::from_millis(50);

pub(crate) struct TerminalEntry {
    thread: ThreadId,
    terminal: Terminal,
}

impl TerminalEntry {
    pub async fn close(self) {
        self.terminal.close().await;
    }
}

impl Inner {
    /// The folder a thread's files live in: its worktree while it exists, else the project
    /// folder for a loose thread that never had one. None for a task without a worktree.
    /// A loose thread whose worktree was removed from disk is an error, not the project
    /// folder: it would make an agent change the user's checkout.
    pub fn work_dir(&self, thread: &Thread) -> Result<Option<PathBuf>> {
        if let Some(wt) = &thread.worktree {
            if wt.exists() {
                return Ok(Some(wt.clone()));
            }
            if thread.stage.is_none() {
                return Err(Error::WorktreeGone(wt.clone()));
            }
        }
        let project = self.project_of(thread)?;
        Ok(thread.stage.is_none().then_some(project.path))
    }

    /// Where a thread may be changed (commits, a shell): its `work_dir`, or an error. This
    /// is never the project folder of a task.
    pub fn write_dir(&self, thread: &Thread) -> Result<PathBuf> {
        self.work_dir(thread)?
            .ok_or_else(|| Error::Invalid("the task has no worktree".into()))
    }

    /// Some checkout of the repository, for what only needs the repository and not the
    /// task's files (asking GitHub about a PR).
    pub fn repo_dir(&self, thread: &Thread) -> Result<PathBuf> {
        Ok(self.project_of(thread)?.path)
    }

    fn gh_override(&self) -> Option<PathBuf> {
        self.st().settings.program_paths.get("gh").cloned()
    }
}

impl Engine {
    pub async fn git_status(&self, id: ThreadId) -> Result<GitStatus> {
        let thread = self.inner.require_thread(&id)?;
        match self.inner.work_dir(&thread)? {
            Some(dir) => git::status(&dir).await,
            // Nothing was changed for the task yet; the user's own changes in the project
            // folder are not its changes.
            None => Ok(GitStatus {
                branch: thread.branch.unwrap_or_default(),
                files: Vec::new(),
            }),
        }
    }

    pub async fn file_diff(&self, id: ThreadId, path: String) -> Result<FileDiff> {
        let thread = self.inner.require_thread(&id)?;
        let dir = self.inner.write_dir(&thread)?;
        git::diff(&dir, &path).await
    }

    /// Takes the thread's gate, so it cannot race the removal of the worktree it writes in.
    pub async fn commit(&self, id: ThreadId, message: String) -> Result<()> {
        let gate = self.inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = self.inner.require_thread(&id)?;
        let dir = self.inner.write_dir(&thread)?;
        match git::commit_all(&dir, &message).await? {
            CommitOutcome::Committed { .. } => Ok(()),
            CommitOutcome::NothingToCommit => {
                Err(Error::Invalid("there is nothing to commit".into()))
            }
        }
    }

    pub async fn list_dir(&self, id: ThreadId, path: String) -> Result<Vec<DirEntry>> {
        let thread = self.inner.require_thread(&id)?;
        match self.inner.work_dir(&thread)? {
            Some(dir) => {
                // A folder that is not a repository simply has no marks.
                let changes = git::status(&dir).await.map(|s| s.files).unwrap_or_default();
                files::list_dir(&dir, &path, &changes).await
            }
            // The project's files can be looked at, but they are not marked: their changes
            // are the user's, not the task's.
            None => files::list_dir(&self.inner.repo_dir(&thread)?, &path, &[]).await,
        }
    }

    pub async fn pr_file_diff(&self, id: ThreadId, path: String) -> Result<FileDiff> {
        let thread = self.inner.require_thread(&id)?;
        // It compares the branch checked out in the folder: the task's, not the user's.
        let dir = self.inner.write_dir(&thread)?;
        let pr = thread.pr.ok_or(Error::NotFound("pull request"))?;
        git::pr_file_diff(&dir, &pr.base, &path).await
    }

    /// Reads the PR again from GitHub. A merge done there takes the task off the board.
    pub async fn pr_refresh(&self, id: ThreadId) -> Result<Option<PullRequest>> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        self.refresh_pr(&id).await
    }

    async fn refresh_pr(&self, id: &ThreadId) -> Result<Option<PullRequest>> {
        let inner = &self.inner;
        let thread = inner.require_thread(id)?;
        let Some(old) = thread.pr.clone() else {
            return Ok(None);
        };
        // `gh` only needs a checkout of the repository.
        let dir = inner.repo_dir(&thread)?;
        let gh = inner.gh_override();
        let mut pr = git::view_pr(gh.as_deref(), &dir, old.number).await?;
        pr.reviewed_by = old.reviewed_by;
        pr.review_summary = old.review_summary;
        let state = pr.state;
        inner.mutate(id, |t| t.pr = Some(pr.clone()));
        match state {
            PrState::Merged => self.finish_merge(&thread, &pr).await?,
            PrState::Closed => {
                inner.mutate(id, |t| {
                    t.status = Status::NeedsYou;
                    t.note = Note::Failed {
                        message: "The pull request was closed without being merged.".into(),
                    };
                });
                inner.save(id).await?;
            }
            PrState::Open | PrState::Draft => inner.save(id).await?,
        }
        Ok(Some(pr))
    }

    pub async fn merge_pr(&self, id: ThreadId) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        // A returned task still has its old PR while the new version is being made and
        // published: merging that PR would leave the new work behind.
        if matches!(thread.status, Status::Running | Status::Queued)
            || thread.stage != Some(Stage::Done)
        {
            return Err(Error::Invalid(
                "the task is working again: merge once its new version is published".into(),
            ));
        }
        let dir = inner.repo_dir(&thread)?;
        let pr = thread.pr.ok_or(Error::NotFound("pull request"))?;
        let gh = inner.gh_override();
        git::merge_pr(gh.as_deref(), &dir, pr.number).await?;
        self.refresh_pr(&id).await?;
        Ok(())
    }

    /// The PR is merged: the task leaves the board's work and its worktree goes, unless it
    /// has changes that were never committed.
    async fn finish_merge(&self, thread: &Thread, pr: &PullRequest) -> Result<()> {
        let inner = &self.inner;
        let project = inner.project_of(thread)?;
        let gh = inner.gh_override();
        let mut note = Note::PrMerged { number: pr.number };
        let mut cleared = false;
        if let (Some(wt), Some(branch)) = (&thread.worktree, &thread.branch) {
            let head = git::pr_head_sha(gh.as_deref(), &project.path, pr.number)
                .await
                .ok();
            match git::remove(
                &project.path,
                &inner.data_dir,
                wt,
                branch,
                true,
                head.as_deref(),
                thread.base.as_ref(),
            )
            .await
            {
                Ok(RemoveOutcome::Removed { .. }) => cleared = true,
                Ok(RemoveOutcome::Dirty) => note = Note::WorktreeKept { path: wt.clone() },
                Err(e) => {
                    tracing::warn!(error = %e, "could not remove the worktree of a merged task");
                }
            }
        }
        inner.mutate(&thread.id, |t| {
            t.status = Status::Done;
            t.note = note;
            if cleared {
                t.worktree = None;
            }
        });
        inner.save(&thread.id).await
    }

    // ------------------------------------------------------------- watching

    /// Only the open thread's folder is watched. None stops watching.
    pub async fn open_thread(&self, id: Option<ThreadId>) -> Result<()> {
        let inner = &self.inner;
        let old = inner.st().watcher.take();
        if let Some((_, task)) = old {
            inner.abort_task(task);
        }
        let Some(id) = id else {
            return Ok(());
        };
        let thread = inner.require_thread(&id)?;
        // A task without a worktree has nothing of its own to watch, and neither does a thread
        // whose worktree is gone (the Git and Files tabs say so).
        let dir = match inner.work_dir(&thread) {
            Ok(Some(dir)) => dir,
            Ok(None) | Err(Error::WorktreeGone(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut watcher = Watcher::start(&dir).await?;
        let (tid, events) = (id.clone(), inner.clone());
        let task = inner.spawn_task(move |_| async move {
            while watcher.changed().await {
                events.emit(Event::FilesChanged {
                    thread_id: tid.clone(),
                });
            }
        });
        if let Some(task) = task {
            inner.st().watcher = Some((id, task));
        }
        Ok(())
    }

    // ------------------------------------------------------------- terminals

    pub async fn terminal_open(
        &self,
        thread_id: ThreadId,
        cols: u16,
        rows: u16,
    ) -> Result<TerminalId> {
        let inner = &self.inner;
        let thread = inner.require_thread(&thread_id)?;
        let dir = inner.write_dir(&thread)?;
        let (tx, mut rx) = mpsc::channel(16);
        let terminal = Terminal::open(&dir, cols, rows, tx).await?;
        let id = TerminalId::generate();
        inner.st().terminals.insert(
            id.clone(),
            TerminalEntry {
                thread: thread_id,
                terminal,
            },
        );
        let (events, tid) = (inner.clone(), id.clone());
        let pump = inner.spawn_task(move |_| async move {
            let mut closed = false;
            while !closed {
                let mut buf = match rx.recv().await {
                    Some(TerminalEvent::Output(text)) => text,
                    Some(TerminalEvent::Closed) | None => break,
                };
                // Gather what arrives in the next moments into one event.
                let until = Instant::now() + COALESCE;
                while buf.len() < CHUNK {
                    tokio::select! {
                        () = sleep_until(until) => break,
                        next = rx.recv() => match next {
                            Some(TerminalEvent::Output(text)) => buf.push_str(&text),
                            Some(TerminalEvent::Closed) | None => {
                                closed = true;
                                break;
                            }
                        },
                    }
                }
                for piece in split_chunks(&buf, CHUNK) {
                    events.emit(Event::TerminalOutput {
                        terminal_id: tid.clone(),
                        data: piece.to_owned(),
                    });
                }
            }
            events.st().terminals.remove(&tid);
            events.emit(Event::TerminalClosed { terminal_id: tid });
        });
        if pump.is_none() {
            inner.st().terminals.remove(&id);
            return Err(Error::Invalid("the app is closing".into()));
        }
        Ok(id)
    }

    pub async fn terminal_write(&self, id: TerminalId, data: String) -> Result<()> {
        let st = self.inner.st();
        st.terminals
            .get(&id)
            .ok_or(Error::NotFound("terminal"))?
            .terminal
            .write(data.as_bytes())
    }

    pub async fn terminal_resize(&self, id: TerminalId, cols: u16, rows: u16) -> Result<()> {
        let st = self.inner.st();
        st.terminals
            .get(&id)
            .ok_or(Error::NotFound("terminal"))?
            .terminal
            .resize(cols, rows)
    }

    pub async fn terminal_close(&self, id: TerminalId) -> Result<()> {
        let entry = self.inner.st().terminals.remove(&id);
        if let Some(entry) = entry {
            entry.close().await;
        }
        Ok(())
    }

    pub(crate) async fn close_terminals_of(&self, thread: &ThreadId) {
        let entries: Vec<TerminalEntry> = {
            let mut st = self.inner.st();
            let ids: Vec<TerminalId> = st
                .terminals
                .iter()
                .filter(|(_, e)| &e.thread == thread)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| st.terminals.remove(id))
                .collect()
        };
        for entry in entries {
            entry.close().await;
        }
    }
}

/// Pieces of at most `max` bytes, cut at character boundaries.
fn split_chunks(text: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = max.min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            cut = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        let (head, tail) = rest.split_at(cut);
        out.push(head);
        rest = tail;
    }
    out
}
