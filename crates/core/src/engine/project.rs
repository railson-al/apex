//! Projects, accounts, settings, board rules, programs, the first-run setup and the data
//! screen.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use super::{Engine, Inner, Rt, now_ms};
use crate::accounts::{LoginOutcome, Secret};
use crate::agent;
use crate::error::{Error, Result};
use crate::git;
use crate::model::*;

pub(crate) struct Login {
    cancel: Option<oneshot::Sender<()>>,
}

/// Takes the "being removed" marks off the projects when the removal ends, however it ends.
struct Unmark<'a> {
    inner: &'a Inner,
    ids: Vec<ProjectId>,
}

impl Drop for Unmark<'_> {
    fn drop(&mut self) {
        let mut st = self.inner.st();
        for id in &self.ids {
            st.removing.remove(id);
        }
    }
}

const PROGRAMS: [&str; 4] = ["claude", "codex", "git", "gh"];
const MARKER: &str = "first-run-done";
const MAX_SLOTS: u8 = 8;
const MAX_ACCOUNT_NAME: usize = 60;

impl Engine {
    // -------------------------------------------------------------- reading

    pub async fn snapshot(&self) -> Result<Snapshot> {
        let st = self.inner.st();
        Ok(Snapshot {
            projects: st.projects.values().cloned().collect(),
            accounts: st.accounts.values().cloned().collect(),
            threads: {
                let mut all: Vec<Thread> =
                    st.threads.values().map(|rt| rt.thread.clone()).collect();
                all.sort_by_key(|t| (t.created_at, t.id.clone()));
                all
            },
            settings: st.settings.clone(),
            board: st.board.clone(),
            project_boards: st.project_boards.clone(),
            programs: st.programs.clone(),
        })
    }

    pub async fn thread_items(
        &self,
        thread_id: ThreadId,
        before_seq: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Item>> {
        self.inner.require_thread(&thread_id)?;
        self.inner
            .store
            .page_items(&thread_id, before_seq, limit.min(1000))
            .await
    }

    // ------------------------------------------------------------- projects

    pub async fn add_project(&self, path: PathBuf) -> Result<Project> {
        let inner = &self.inner;
        let path = tokio::fs::canonicalize(&path)
            .await
            .map_err(|_| Error::Invalid(format!("{} is not a folder", path.display())))?;
        if !tokio::fs::metadata(&path).await?.is_dir() {
            return Err(Error::Invalid(format!(
                "{} is not a folder",
                path.display()
            )));
        }
        if let Some(existing) = inner.st().projects.values().find(|p| p.path == path) {
            return Ok(existing.clone());
        }
        let name = path.file_name().map_or_else(
            || "project".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        let project = Project {
            id: ProjectId::generate(),
            name,
            path,
            trusted: false,
            allowed_accounts: None,
        };
        inner.store.upsert_project(&project).await?;
        inner
            .st()
            .projects
            .insert(project.id.clone(), project.clone());
        inner.emit(Event::Project {
            project: project.clone(),
        });
        Ok(project)
    }

    async fn change_project(
        &self,
        id: &ProjectId,
        change: impl FnOnce(&mut Project) -> Result<()>,
    ) -> Result<()> {
        let inner = &self.inner;
        let mut project = inner
            .st()
            .projects
            .get(id)
            .cloned()
            .ok_or(Error::NotFound("project"))?;
        change(&mut project)?;
        inner.store.upsert_project(&project).await?;
        inner.st().projects.insert(id.clone(), project.clone());
        inner.emit(Event::Project { project });
        Ok(())
    }

    pub async fn trust_project(&self, id: ProjectId) -> Result<()> {
        self.change_project(&id, |p| {
            p.trusted = true;
            Ok(())
        })
        .await
    }

    pub async fn set_allowed_accounts(
        &self,
        id: ProjectId,
        accounts: Option<Vec<AccountId>>,
    ) -> Result<()> {
        if let Some(list) = &accounts {
            let st = self.inner.st();
            if let Some(unknown) = list.iter().find(|a| !st.accounts.contains_key(a)) {
                return Err(Error::Invalid(format!("unknown account {unknown}")));
            }
        }
        self.change_project(&id, |p| {
            p.allowed_accounts = accounts;
            Ok(())
        })
        .await
    }

    /// Stops the agents of the project and forgets its threads and rules. The repository is
    /// never touched; a worktree with changes stays on disk.
    ///
    /// The project is marked first, so nothing new is created in it; then the gate of every
    /// thread is taken (what was running through a gate finishes first) and kept until the
    /// threads are gone from the state.
    pub async fn remove_project(&self, id: ProjectId) -> Result<()> {
        let inner = &self.inner;
        let (project, gates) = {
            let mut st = inner.st();
            let project = st
                .projects
                .get(&id)
                .cloned()
                .ok_or(Error::NotFound("project"))?;
            // Somebody else is already removing it.
            if !st.removing.insert(id.clone()) {
                return Err(Error::NotFound("project"));
            }
            let gates: Vec<_> = st
                .threads
                .values()
                .filter(|rt| rt.thread.project_id == id)
                .map(|rt| (rt.thread.id.clone(), rt.gate.clone()))
                .collect();
            (project, gates)
        };
        // However this ends (an error, or the caller giving up), the mark goes away.
        let _marked = Unmark {
            inner,
            ids: vec![id.clone()],
        };
        let projects = BTreeMap::from([(id.clone(), project)]);
        let held = self.retire_threads(&projects, gates).await;
        inner.store.delete_project(&id).await?;
        let threads: Vec<ThreadId> = {
            let mut st = inner.st();
            let threads: Vec<ThreadId> = st
                .threads
                .values()
                .filter(|rt| rt.thread.project_id == id)
                .map(|rt| rt.thread.id.clone())
                .collect();
            for tid in &threads {
                st.threads.remove(tid);
            }
            st.projects.remove(&id);
            st.project_boards.remove(&id);
            threads
        };
        for tid in threads {
            inner.emit(Event::ThreadRemoved { thread_id: tid });
        }
        inner.emit(Event::ProjectRemoved { project_id: id });
        // Only now may whoever waited for a gate go on: the thread is not there any more.
        drop(held);
        Ok(())
    }

    /// Takes the gates (in id order, which is how `gates` comes), then for every thread that
    /// is still there ends its terminals and run and removes its worktree when clean.
    /// Returns the held gates: the caller keeps them until the threads are gone.
    async fn retire_threads(
        &self,
        projects: &BTreeMap<ProjectId, Project>,
        gates: Vec<(ThreadId, Arc<tokio::sync::Mutex<()>>)>,
    ) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let inner = &self.inner;
        let mut held = Vec::with_capacity(gates.len());
        for (tid, gate) in gates {
            held.push(gate.lock_owned().await);
            // Deleted while this waited for its gate.
            let Some(thread) = inner.thread(&tid) else {
                continue;
            };
            self.close_terminals_of(&tid).await;
            self.end_run(&tid, true).await;
            // The run may have changed the thread (its branch, its worktree).
            let thread = inner.thread(&tid).unwrap_or(thread);
            if let Some(project) = projects.get(&thread.project_id) {
                self.remove_worktree_if_clean(project, &thread).await;
            }
        }
        held
    }

    // ------------------------------------------------------------- accounts

    /// Subscription: returns at once, `Disconnected`, and the login goes on in the
    /// background. API key: the account is ready and its models are read in the background.
    pub async fn connect_account(
        &self,
        provider: Provider,
        kind: AccountKind,
        name: String,
        key: Option<Secret>,
    ) -> Result<Account> {
        let inner = &self.inner;
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(Error::Invalid("the account needs a name".into()));
        }
        let account = match kind {
            AccountKind::ApiKey => {
                let key = key.ok_or_else(|| Error::Invalid("an API key is required".into()))?;
                inner.accounts.add_api_key(provider, &name, 1, key).await?
            }
            AccountKind::Subscription => {
                if key.is_some() {
                    return Err(Error::Invalid("a subscription account has no key".into()));
                }
                inner.accounts.add_subscription(provider, &name, 1).await?
            }
        };
        let account = inner.merge_account(account);
        inner.emit_account(&account);
        inner.bump_accounts();
        match kind {
            AccountKind::ApiKey => self.spawn_refresh(&account.id),
            AccountKind::Subscription => {
                // The account is new, so no login runs for it yet. Should the app be
                // closing, it simply stays disconnected.
                let _ = self.spawn_login(&account.id, true);
            }
        }
        Ok(account)
    }

    pub async fn set_account_key(&self, id: AccountId, key: Secret) -> Result<()> {
        let account = self.inner.accounts.set_api_key(&id, key).await?;
        let account = self.inner.merge_account(account);
        self.inner.emit_account(&account);
        self.inner.bump_accounts();
        self.spawn_refresh(&id);
        Ok(())
    }

    pub async fn login_account(&self, id: AccountId) -> Result<()> {
        let kind = self
            .inner
            .account(&id)
            .ok_or(Error::NotFound("account"))?
            .kind;
        if kind != AccountKind::Subscription {
            return Err(Error::Invalid("only subscription accounts log in".into()));
        }
        self.spawn_login(&id, false)
    }

    pub async fn cancel_login(&self, id: AccountId) -> Result<()> {
        let cancel = self
            .inner
            .st()
            .logins
            .get_mut(&id)
            .and_then(|l| l.cancel.take());
        if let Some(tx) = cancel {
            let _ = tx.send(());
        }
        Ok(())
    }

    /// Gives an account its nickname and color. The name is trimmed; empty, too long or with
    /// control characters is refused. Goes through `Accounts::update`, so it cannot undo a
    /// login, a model list or a limit that lands at the same time.
    pub async fn update_account(
        &self,
        id: AccountId,
        name: String,
        color: Option<AccountColor>,
    ) -> Result<()> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(Error::Invalid("the account name cannot be empty".into()));
        }
        if name.chars().count() > MAX_ACCOUNT_NAME {
            return Err(Error::Invalid(format!(
                "the account name has at most {MAX_ACCOUNT_NAME} characters"
            )));
        }
        if name.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "the account name has a control character".into(),
            ));
        }
        let account = self
            .inner
            .accounts
            .update(&id, |a| {
                a.name = name;
                a.color = color;
            })
            .await?;
        let account = self.inner.merge_account(account);
        self.inner.emit_account(&account);
        self.inner.bump_accounts();
        Ok(())
    }

    pub async fn set_account_slots(&self, id: AccountId, slots: u8) -> Result<()> {
        if !(1..=MAX_SLOTS).contains(&slots) {
            return Err(Error::Invalid(format!("slots must be 1 to {MAX_SLOTS}")));
        }
        let account = self.inner.accounts.update(&id, |a| a.slots = slots).await?;
        let account = self.inner.merge_account(account);
        self.inner.emit_account(&account);
        self.inner.bump_accounts();
        Ok(())
    }

    /// Stops what runs on the account, deletes it (and its key and folder when the app made
    /// them), and moves the board's stages to another account when there is one. Threads that
    /// chose it keep their choice; running them says why they cannot.
    pub async fn disconnect_account(&self, id: AccountId) -> Result<()> {
        let inner = &self.inner;
        if inner.account(&id).is_none() {
            return Err(Error::NotFound("account"));
        }
        let users: Vec<ThreadId> = inner
            .st()
            .threads
            .iter()
            .filter(|(_, rt)| {
                rt.run
                    .as_ref()
                    .is_some_and(|r| r.account.as_ref() == Some(&id))
            })
            .map(|(t, _)| t.clone())
            .collect();
        for tid in users {
            self.end_run(&tid, false).await;
        }
        // A login still going on goes away with it.
        let _ = self.cancel_login(id.clone()).await;
        inner.accounts.remove(&id).await?;
        {
            let mut st = inner.st();
            st.accounts.remove(&id);
            if let Some(timer) = st.limit_timers.remove(&id)
                && let Some(h) = st.tasks.get(&timer)
            {
                h.abort();
            }
        }
        inner.drop_waiters(&id);
        inner.emit(Event::AccountRemoved {
            account_id: id.clone(),
        });
        inner.bump_accounts();
        self.reassign_boards(&id).await?;
        Ok(())
    }

    async fn reassign_boards(&self, gone: &AccountId) -> Result<()> {
        let inner = &self.inner;
        let (accounts, default, projects) = {
            let st = inner.st();
            (
                st.accounts.values().cloned().collect::<Vec<_>>(),
                st.board.clone(),
                st.project_boards.clone(),
            )
        };
        let fix = |mut board: BoardConfig| -> BoardConfig {
            for cfg in board.stages.values_mut() {
                if &cfg.selection.account_id == gone
                    && let Some(sel) = fallback(&accounts, &cfg.selection)
                {
                    cfg.selection = sel;
                }
                if cfg.reserve.as_ref().is_some_and(|r| &r.account_id == gone) {
                    cfg.reserve = None;
                }
            }
            board
        };
        let mut changed = false;
        if let Some(board) = default {
            if accounts.is_empty() {
                inner.store.save_board(None, None).await?;
                inner.st().board = None;
                changed = true;
            } else {
                let fixed = fix(board.clone());
                if fixed != board {
                    inner.store.save_board(None, Some(&fixed)).await?;
                    inner.st().board = Some(fixed);
                    changed = true;
                }
            }
        }
        for (pid, board) in projects {
            let fixed = fix(board.clone());
            if fixed != board {
                inner.store.save_board(Some(&pid), Some(&fixed)).await?;
                inner.st().project_boards.insert(pid, fixed);
                changed = true;
            }
        }
        if changed {
            inner.emit(Event::Reload);
        }
        Ok(())
    }

    /// One login per account. The entry is made before the task starts, in the same lock as
    /// the check, so two calls cannot both start one and a task that ends at once finds its
    /// entry to remove. A login that already runs makes this a no-op (a double click is not
    /// an error); one that is being cancelled is still there until its process is dead.
    fn spawn_login(&self, id: &AccountId, fresh: bool) -> Result<()> {
        let inner = self.inner.clone();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        {
            let mut st = inner.st();
            match st.logins.get(id) {
                Some(Login { cancel: Some(_) }) => return Ok(()),
                Some(Login { cancel: None }) => {
                    return Err(Error::Invalid(
                        "the login is being cancelled; try again in a moment".into(),
                    ));
                }
                None => {}
            }
            st.logins.insert(
                id.clone(),
                Login {
                    cancel: Some(cancel_tx),
                },
            );
        }
        let task_inner = inner.clone();
        let account = id.clone();
        let started = inner.spawn_task(move |_| async move {
            login_task(task_inner, account, fresh, cancel_rx).await;
        });
        if started.is_none() {
            inner.st().logins.remove(id);
            return Err(Error::Invalid("the app is closing".into()));
        }
        Ok(())
    }

    pub(crate) fn spawn_refresh(&self, id: &AccountId) {
        let inner = self.inner.clone();
        let id = id.clone();
        let task_inner = inner.clone();
        inner.spawn_task(move |_| async move {
            task_inner.refresh_models(&id).await;
        });
    }

    // ------------------------------------------------------------- settings

    pub async fn update_settings(&self, settings: Settings) -> Result<()> {
        let inner = &self.inner;
        inner.store.save_settings(&settings).await?;
        let paths_changed = {
            let mut st = inner.st();
            let changed = st.settings.program_paths != settings.program_paths;
            st.settings = settings;
            changed
        };
        if paths_changed {
            let task_inner = inner.clone();
            inner.spawn_task(move |_| async move {
                task_inner.detect_programs().await;
            });
        }
        inner.emit(Event::Reload);
        Ok(())
    }

    pub async fn update_board(
        &self,
        project_id: Option<ProjectId>,
        board: Option<BoardConfig>,
    ) -> Result<()> {
        let inner = &self.inner;
        if let Some(pid) = &project_id
            && !inner.st().projects.contains_key(pid)
        {
            return Err(Error::NotFound("project"));
        }
        if let Some(b) = &board
            && b.max_rounds == 0
        {
            return Err(Error::Invalid("max_rounds must be at least 1".into()));
        }
        inner
            .store
            .save_board(project_id.as_ref(), board.as_ref())
            .await?;
        {
            let mut st = inner.st();
            match (&project_id, board) {
                (Some(p), Some(b)) => {
                    st.project_boards.insert(p.clone(), b);
                }
                (Some(p), None) => {
                    st.project_boards.remove(p);
                }
                (None, b) => st.board = b,
            }
        }
        // A task that waits for the user shows the model its next run takes from these rules.
        let idle: Vec<ThreadId> = inner
            .st()
            .threads
            .values()
            .filter(|rt| {
                rt.thread.stage.is_some()
                    && !matches!(rt.thread.status, Status::Running | Status::Queued)
            })
            .map(|rt| rt.thread.id.clone())
            .collect();
        for id in idle {
            if inner.align_selection(&id) {
                inner.save(&id).await?;
            }
        }
        inner.emit(Event::Reload);
        Ok(())
    }

    // ----------------------------------------------------------------- data

    pub async fn data_usage(&self) -> Result<DataUsage> {
        let merged: Vec<PathBuf> = self
            .inner
            .st()
            .threads
            .values()
            .filter(|rt| {
                rt.thread
                    .pr
                    .as_ref()
                    .is_some_and(|p| p.state == PrState::Merged)
            })
            .filter_map(|rt| rt.thread.worktree.clone())
            .collect();
        self.inner.store.data_usage(merged).await
    }

    /// Removes the worktrees of merged tasks, never one with changes. Each thread is looked
    /// at again once its gate is taken: what the list said may be out of date by then.
    pub async fn clean_worktrees(&self) -> Result<()> {
        let inner = &self.inner;
        let merged = |t: &Thread| {
            t.worktree.is_some() && t.pr.as_ref().is_some_and(|p| p.state == PrState::Merged)
        };
        let candidates: Vec<ThreadId> = inner
            .st()
            .threads
            .values()
            .filter(|rt| merged(&rt.thread))
            .map(|rt| rt.thread.id.clone())
            .collect();
        for id in candidates {
            let Ok(gate) = inner.gate(&id) else {
                continue;
            };
            let _order = gate.lock().await;
            let thread = {
                let st = inner.st();
                match st.threads.get(&id) {
                    // Something is working in it: not now.
                    Some(rt) if rt.run.is_none() && merged(&rt.thread) => rt.thread.clone(),
                    _ => continue,
                }
            };
            let Ok(project) = inner.project_of(&thread) else {
                continue;
            };
            if self.remove_worktree_if_clean(&project, &thread).await {
                let number = thread.pr.as_ref().map_or(0, |p| p.number);
                inner.mutate(&thread.id, |t| {
                    t.worktree = None;
                    t.note = Note::PrMerged { number };
                });
                inner.save(&thread.id).await?;
            }
        }
        Ok(())
    }

    pub async fn export_data(&self, path: PathBuf) -> Result<()> {
        self.inner.store.export_data(&path).await
    }

    /// Stops every agent and terminal, removes worktrees that are clean, then deletes the
    /// database, logs, keys and the account folders the app made. Like `remove_project`, it
    /// marks the projects, takes every gate and keeps them until the state is empty.
    pub async fn delete_all_data(&self) -> Result<()> {
        let inner = &self.inner;
        let (projects, gates) = {
            let mut st = inner.st();
            let projects = st.projects.clone();
            st.removing.extend(projects.keys().cloned());
            let gates: Vec<_> = st
                .threads
                .values()
                .map(|rt| (rt.thread.id.clone(), rt.gate.clone()))
                .collect();
            (projects, gates)
        };
        let _marked = Unmark {
            inner,
            ids: projects.keys().cloned().collect(),
        };
        let held = self.retire_threads(&projects, gates).await;
        inner.accounts.delete_all_data().await?;
        let _ = tokio::fs::remove_file(inner.data_dir.join(MARKER)).await;
        {
            let mut st = inner.st();
            st.threads.clear();
            st.projects.clear();
            st.accounts.clear();
            st.settings = Settings::default();
            st.board = None;
            st.project_boards.clear();
            st.queue.clear();
        }
        inner.emit(Event::Reload);
        drop(held);
        Ok(())
    }

    // -------------------------------------------------------------- startup

    pub(super) async fn start_background(&self) {
        let inner = &self.inner;
        let sched = inner.clone();
        inner.spawn_task(move |_| async move {
            super::scheduler::scheduler_task(sched).await;
        });
        self.repair_after_start().await;
        if inner.opts.background_setup {
            let setup = inner.clone();
            let engine = self.clone();
            inner.spawn_task(move |_| async move {
                setup.detect_programs().await;
                engine.first_run().await;
                let ids: Vec<AccountId> = setup.st().accounts.keys().cloned().collect();
                for id in ids {
                    let task_inner = setup.clone();
                    setup.spawn_task(move |_| async move {
                        task_inner.check_account(&id).await;
                    });
                }
            });
        }
    }

    /// Queued work survives a restart in the To do column; anything else that was waiting
    /// for a slot lost its place and waits for the user.
    async fn repair_after_start(&self) {
        let inner = &self.inner;
        let threads: Vec<Thread> = inner
            .st()
            .threads
            .values()
            .map(|rt| rt.thread.clone())
            .filter(|t| t.status == Status::Queued)
            .collect();
        for thread in threads {
            if thread.stage == Some(Stage::Todo) {
                let _ = self.start_queued_task(&thread.id).await;
            } else {
                let _ = inner
                    .set_status(&thread.id, Status::NeedsYou, Note::Interrupted)
                    .await;
            }
        }
    }

    /// Adopts the user's own `claude` and `codex` logins, once.
    async fn first_run(&self) {
        let inner = &self.inner;
        let marker = inner.data_dir.join(MARKER);
        if tokio::fs::try_exists(&marker).await.unwrap_or(true) || !inner.st().accounts.is_empty() {
            return;
        }
        for (provider, program) in [(Provider::Claude, "claude"), (Provider::Codex, "codex")] {
            let Ok(path) = inner.program(program).await else {
                continue;
            };
            match inner
                .accounts
                .adopt_default(provider, "Default", &path)
                .await
            {
                Ok(Some(account)) => {
                    let account = inner.merge_account(account);
                    inner.emit_account(&account);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "could not adopt the existing login"),
            }
        }
        let _ = tokio::fs::write(&marker, b"").await;
        inner.bump_accounts();
    }
}

async fn login_task(inner: Arc<Inner>, id: AccountId, fresh: bool, cancel: oneshot::Receiver<()>) {
    let Some(account) = inner.account(&id) else {
        inner.st().logins.remove(&id);
        return;
    };
    let outcome = async {
        let program = inner
            .program(match account.provider {
                Provider::Claude => "claude",
                Provider::Codex => "codex",
            })
            .await?;
        let cancelled = async {
            // A dropped sender is not a cancel.
            if cancel.await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        // The programs open the browser themselves. The link can carry a one-time code:
        // it goes to the UI as an event and nowhere else, not even to the log.
        inner
            .accounts
            .login(
                &id,
                &program,
                |url| {
                    if let Some(url) = LoginUrl::parse(url) {
                        inner.emit(Event::LoginLink {
                            account_id: id.clone(),
                            url,
                        });
                    }
                },
                cancelled,
            )
            .await
    }
    .await;
    inner.st().logins.remove(&id);
    let failure = match &outcome {
        Ok(LoginOutcome::Finished(AccountState::Ready | AccountState::Limited { .. })) => {
            inner.reload_account(&id).await;
            inner.bump_accounts();
            inner.refresh_models(&id).await;
            return;
        }
        Ok(LoginOutcome::Cancelled) => None,
        Ok(LoginOutcome::TimedOut) => Some(LoginFailure::TimedOut),
        Ok(LoginOutcome::Finished(_)) => Some(LoginFailure::Refused),
        Err(Error::ProgramNotFound(_)) => Some(LoginFailure::ProgramMissing),
        Err(_) => Some(LoginFailure::Failed),
    };
    if fresh {
        // Never connected: nothing of it is worth keeping.
        if inner.accounts.remove(&id).await.is_ok() {
            inner.st().accounts.remove(&id);
            inner.emit(Event::AccountRemoved {
                account_id: id.clone(),
            });
        }
    } else {
        inner.reload_account(&id).await;
    }
    if let Some(reason) = failure {
        inner.emit(Event::LoginFailed {
            account_id: id,
            provider: account.provider,
            name: account.name,
            reason,
        });
    }
}

fn fallback(accounts: &[Account], old: &Selection) -> Option<Selection> {
    let wanted = accounts
        .iter()
        .find(|a| a.models.iter().any(|m| m.id == old.model));
    let account = wanted.or_else(|| accounts.iter().find(|a| !a.models.is_empty()))?;
    let model = account
        .models
        .iter()
        .find(|m| m.id == old.model)
        .or_else(|| account.models.first())?;
    Some(Selection {
        account_id: account.id.clone(),
        model: model.id.clone(),
        effort: pick_effort(model),
    })
}

fn pick_effort(model: &ModelInfo) -> Option<String> {
    model.default_effort.clone().or_else(|| {
        model
            .efforts
            .iter()
            .find(|e| e.as_str() == "medium")
            .cloned()
    })
}

/// Sensible rules for the first account(s): Claude plans and reviews with opus and writes
/// code with sonnet; Codex uses its default model; with both, each does what it is best at.
pub(crate) fn default_board(accounts: &[Account]) -> Option<BoardConfig> {
    let ready = |p: Provider| {
        accounts
            .iter()
            .find(|a| a.provider == p && !a.models.is_empty())
    };
    let pick = |account: &Account, wanted: &str| -> Option<Selection> {
        let model = account
            .models
            .iter()
            .find(|m| m.id == wanted)
            .or_else(|| account.models.first())?;
        Some(Selection {
            account_id: account.id.clone(),
            model: model.id.clone(),
            effort: pick_effort(model),
        })
    };
    let claude = ready(Provider::Claude);
    let codex = ready(Provider::Codex);
    let (searching, planning, implementation, review) = match (claude, codex) {
        (Some(c), Some(x)) => (pick(x, ""), pick(c, "opus"), pick(c, "sonnet"), pick(x, "")),
        (Some(c), None) => (
            pick(c, "sonnet"),
            pick(c, "opus"),
            pick(c, "sonnet"),
            pick(c, "opus"),
        ),
        (None, Some(x)) => (pick(x, ""), pick(x, ""), pick(x, ""), pick(x, "")),
        (None, None) => return None,
    };
    let stage = |selection: Option<Selection>| {
        selection.map(|selection| StageConfig {
            selection,
            reserve: None,
        })
    };
    let mut stages = std::collections::BTreeMap::new();
    for (key, cfg) in [
        (AgentStage::Searching, stage(searching)),
        (AgentStage::Planning, stage(planning)),
        (AgentStage::Implementation, stage(implementation)),
        (AgentStage::Review, stage(review)),
    ] {
        stages.insert(key, cfg?);
    }
    Some(BoardConfig {
        stages,
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    })
}

impl Inner {
    /// The project a thread may be created in: not gone and not on its way out.
    pub fn open_project(&self, id: &ProjectId) -> Result<Project> {
        let st = self.st();
        if st.removing.contains(id) {
            return Err(Error::NotFound("project"));
        }
        st.projects
            .get(id)
            .cloned()
            .ok_or(Error::NotFound("project"))
    }

    /// Saves a new thread, puts it in the state and tells the subscribers. It comes with its
    /// gate already held by the caller: whatever the user does to it next waits until the
    /// caller has finished starting it. The project is checked again under the same lock as
    /// the insert, because a removal may have begun while the row was being written; the
    /// row is then taken back, so no thread outlives its project.
    pub async fn add_thread(&self, thread: &Thread) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        self.store.upsert_thread(thread).await?;
        let rt = Rt::new(thread.clone(), Default::default());
        let placed = rt
            .gate
            .clone()
            .try_lock_owned()
            .map_err(|_| Error::Invalid("a new thread's gate is taken".into()))
            .and_then(|gate| {
                let mut st = self.st();
                if st.removing.contains(&thread.project_id)
                    || !st.projects.contains_key(&thread.project_id)
                {
                    return Err(Error::NotFound("project"));
                }
                st.threads.insert(thread.id.clone(), rt);
                Ok(gate)
            });
        match placed {
            Ok(gate) => {
                self.emit(Event::Thread {
                    thread: Box::new(thread.clone()),
                });
                Ok(gate)
            }
            Err(e) => {
                let _ = self.store.delete_thread(&thread.id).await;
                Err(e)
            }
        }
    }

    pub async fn reload_account(&self, id: &AccountId) {
        if let Ok(Some(stored)) = self.store.account(id).await {
            let account = self.merge_account(stored.account);
            self.emit_account(&account);
        }
    }

    /// Asks the official program which models the account has, then makes sure the board
    /// has rules.
    pub async fn refresh_models(self: &Arc<Self>, id: &AccountId) {
        let Some(account) = self.account(id) else {
            return;
        };
        let name = match account.provider {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        };
        let result = async {
            let program = self.program(name).await?;
            let env = self.accounts.env(id).await?;
            agent::probe(account.provider, &program, &env).await
        }
        .await;
        match result {
            // Models and identity are saved together, and only the fields the probe owns:
            // a rename that lands meanwhile is not undone.
            Ok(probe) if probe.logged_in => {
                let (models, email, plan) = (probe.models, probe.email, probe.plan);
                let identity_changed = account.email != email || account.plan != plan;
                if !models.is_empty() || identity_changed {
                    let saved = self
                        .accounts
                        .update(id, |a| {
                            if !models.is_empty() {
                                a.models = models;
                            }
                            a.email = email;
                            a.plan = plan;
                        })
                        .await;
                    if let Ok(updated) = saved {
                        let updated = self.merge_account(updated);
                        self.emit_account(&updated);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not read the models of an account"),
        }
        self.ensure_board().await;
        self.bump_accounts();
    }

    pub async fn check_account(self: &Arc<Self>, id: &AccountId) {
        let Some(account) = self.account(id) else {
            return;
        };
        let name = match account.provider {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        };
        if let Ok(program) = self.program(name).await
            && self.accounts.check(id, &program).await.is_ok()
        {
            self.reload_account(id).await;
            self.bump_accounts();
        }
        self.refresh_models(id).await;
    }

    /// The board has no rules until an account exists: then it gets the default ones.
    async fn ensure_board(&self) {
        let accounts: Vec<Account> = self.st().accounts.values().cloned().collect();
        if self.st().board.is_some() {
            return;
        }
        let Some(board) = default_board(&accounts) else {
            return;
        };
        if self.store.save_board(None, Some(&board)).await.is_ok() {
            let mut st = self.st();
            if st.board.is_none() {
                st.board = Some(board);
                drop(st);
                self.emit(Event::Reload);
            }
        }
    }

    pub async fn detect_programs(self: &Arc<Self>) {
        let paths = self.st().settings.program_paths.clone();
        let mut found = Vec::new();
        for name in PROGRAMS {
            let over = paths.get(name).map(PathBuf::as_path);
            let path = crate::platform::find_program(name, over).await.ok();
            let version = match &path {
                Some(p) => program_version(p).await,
                None => None,
            };
            found.push(ProgramStatus {
                name: name.to_owned(),
                path,
                version,
            });
        }
        self.st().programs = found;
        self.emit(Event::Reload);
    }

    /// The account hit its limit: nobody starts on it until it resets.
    pub async fn mark_limited(self: &Arc<Self>, id: &AccountId, resets_at: Option<Millis>) {
        let Ok(account) = self
            .accounts
            .update(id, |a| a.state = AccountState::Limited { resets_at })
            .await
        else {
            return;
        };
        let account = self.merge_account(account);
        self.emit_account(&account);
        let wait = match resets_at {
            Some(at) => Duration::from_millis(u64::try_from((at - now_ms()).max(0)).unwrap_or(0)),
            None => self.opts.limit_retry,
        };
        let (inner, account_id) = (self.clone(), id.clone());
        let timer = self.spawn_task(move |_| async move {
            tokio::time::sleep(wait).await;
            inner.expire_limit(&account_id, resets_at).await;
        });
        if let Some(timer) = timer {
            let old = self.st().limit_timers.insert(id.clone(), timer);
            if let Some(old) = old {
                self.abort_task(old);
            }
        }
        self.bump_accounts();
    }

    async fn expire_limit(&self, id: &AccountId, resets_at: Option<Millis>) {
        let still = self
            .account(id)
            .is_some_and(|a| a.state == AccountState::Limited { resets_at });
        if still {
            self.set_ready(id).await;
        }
    }

    pub async fn clear_limit(&self, id: &AccountId) {
        if self
            .account(id)
            .is_some_and(|a| matches!(a.state, AccountState::Limited { .. }))
        {
            self.set_ready(id).await;
        }
    }

    async fn set_ready(&self, id: &AccountId) {
        if let Ok(account) = self
            .accounts
            .update(id, |a| a.state = AccountState::Ready)
            .await
        {
            let account = self.merge_account(account);
            self.emit_account(&account);
            self.bump_accounts();
        }
    }
}

pub(super) async fn program_version(program: &Path) -> Option<String> {
    let opts = git::Opts {
        read_only: true,
        stdin: None,
        timeout: Duration::from_secs(5),
        max_out: 4096,
        env: &[],
    };
    let out = git::exec(
        git::Tool::Git,
        program,
        &std::env::temp_dir(),
        &["--version"],
        opts,
        &[],
    )
    .await
    .ok()?;
    out.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(100)
            .collect()
    })
}
