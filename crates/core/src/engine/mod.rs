//! The engine: the only thing a front end talks to.
//!
//! # How it is built
//!
//! * **State** lives in memory behind one short-lived `std::sync::Mutex` (`State`), never held
//!   across an `.await`. SQLite is the durable copy: every change is written first and
//!   broadcast second, so an event a subscriber saw is always in the database.
//! * **Ordering.** Each thread has a *journal* lock (an async mutex used as a queue): saving a
//!   thread or an item and broadcasting it happen under it, so the order on the wire is the
//!   order on disk, and the last save always writes the newest in-memory state. It is held
//!   across the store call on purpose and nothing else is awaited under it.
//! * **Operations** of the public API on one thread are serialised by a second async mutex, the
//!   thread's *gate*. Runs never take it, so a gate holder may wait for a run to end. A new
//!   thread is born with its gate held by its creator. Whoever needs several gates (removing a
//!   project, deleting all data) takes them in thread id order and keeps them until the
//!   threads are gone from the state, so what was waiting finds `NotFound` and nothing else
//!   takes a second gate while holding one.
//! * **Runs.** Every running agent has one owned driver task (`Ctx`): a chat for a loose thread
//!   (`threads.rs`) or a pipeline for a board task (`board.rs`). They own the provider
//!   `Session`, consume its events (`runner.rs`) and take a slot of the account
//!   (`scheduler.rs`). The engine keeps every task's handle; `shutdown` ends them all.
//! * **Terminals** push their output through a coalescing pump (one event per 50 ms per
//!   terminal, at most 16 KB each), so a flood cannot push other events out of the broadcast
//!   channel. The channel holds 1024 events; a subscriber that falls behind gets `Lagged` and
//!   must read the snapshot again, as after `Reload`.

mod autoallow;
mod board;
mod placement;
mod project;
mod prompts;
mod runner;
mod scheduler;
mod threads;
mod update;
mod workspace;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::accounts::{Accounts, Keychain};
use crate::error::{Error, Result};
use crate::model::*;
use crate::store::{ItemChange, Store, ThreadInternal};

pub(crate) use runner::RunCmd;
use scheduler::Waiter;

/// Capacity of the broadcast channel. See the module docs.
const EVENT_CAPACITY: usize = 1024;
/// How long runs get to close their sessions on shutdown before they are cancelled.
const RUN_GRACE: Duration = Duration::from_millis(2500);

pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub keychain: Arc<dyn Keychain>,
}

/// Knobs that tests turn; `Default` is what the app uses.
#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Where the user's own `.claude` and `.codex` are looked for (and their account
    /// variables are then ignored). None: the real home folder and environment.
    pub home: Option<PathBuf>,
    /// A loose session kept alive after a turn is shut down after this long.
    pub idle_timeout: Duration,
    /// An agent waiting for a permission answer is shut down after this long.
    pub permission_timeout: Duration,
    /// When an account's limit has no reset time, it is tried again after this long.
    pub limit_retry: Duration,
    /// How long a login may wait for the user before it counts as failed.
    pub login_timeout: Duration,
    /// How long the official updater of a program may run before it is killed.
    pub update_timeout: Duration,
    /// Look for the programs, check the accounts and adopt the user's own logins at startup.
    pub background_setup: bool,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            home: None,
            idle_timeout: Duration::from_secs(300),
            permission_timeout: Duration::from_secs(300),
            limit_retry: Duration::from_secs(900),
            login_timeout: crate::accounts::LOGIN_TIMEOUT,
            update_timeout: Duration::from_secs(300),
            background_setup: true,
        }
    }
}

/// Cheap to clone; every clone is the same engine.
#[derive(Clone)]
pub struct Engine {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub events: broadcast::Sender<Event>,
    pub store: Store,
    pub accounts: Accounts,
    pub data_dir: PathBuf,
    pub opts: EngineOptions,
    pub state: Mutex<State>,
    /// Wakes the scheduler: a slot was freed or a waiter was added.
    pub sched: tokio::sync::Notify,
    /// Bumped when an account changes in a way that may unblock someone.
    pub accounts_gen: watch::Sender<u64>,
    /// The fetches the core itself runs.
    pub fetches: placement::Fetches,
}

pub(crate) struct State {
    pub projects: BTreeMap<ProjectId, Project>,
    /// Projects that are being removed (or wiped with all data): nothing new may be created
    /// in them, though their threads are still here until the removal is done.
    pub removing: HashSet<ProjectId>,
    pub accounts: BTreeMap<AccountId, Account>,
    pub threads: BTreeMap<ThreadId, Rt>,
    pub settings: Settings,
    pub board: Option<BoardConfig>,
    pub project_boards: BTreeMap<ProjectId, BoardConfig>,
    pub programs: Vec<ProgramStatus>,
    pub queue: Vec<Waiter>,
    pub tasks: HashMap<u64, JoinHandle<()>>,
    pub next_id: u64,
    pub logins: HashMap<AccountId, project::Login>,
    pub terminals: HashMap<TerminalId, workspace::TerminalEntry>,
    pub watcher: Option<(ThreadId, u64)>,
    pub limit_timers: HashMap<AccountId, u64>,
    /// See `Inner::folder_gate`.
    pub folders: HashMap<ProjectId, Arc<tokio::sync::Mutex<()>>>,
    /// Providers whose program is being updated: no agent of theirs may start.
    pub updating: HashSet<Provider>,
    pub closing: bool,
}

/// A thread and what only the engine knows about it.
pub(crate) struct Rt {
    pub thread: Thread,
    pub internal: ThreadInternal,
    pub run: Option<RunHandle>,
    pub gate: Arc<tokio::sync::Mutex<()>>,
    pub journal: Arc<tokio::sync::Mutex<()>>,
    /// An agent is working (a turn or a stage) right now.
    pub busy: bool,
}

impl Rt {
    pub fn new(thread: Thread, internal: ThreadInternal) -> Self {
        Self {
            thread,
            internal,
            run: None,
            gate: Arc::default(),
            journal: Arc::default(),
            busy: false,
        }
    }
}

pub(crate) struct RunHandle {
    pub id: u64,
    pub cmds: mpsc::Sender<RunCmd>,
    pub done: watch::Receiver<bool>,
    /// The account whose agent is running, to stop it when that account goes away.
    pub account: Option<AccountId>,
    /// The run has left its main loop: it takes no more commands.
    pub ending: bool,
}

pub(crate) enum Handoff {
    Taken,
    NoRun,
    /// The run is ending: wait for it, then start a new one.
    Ending(watch::Receiver<bool>),
    Full,
}

pub fn now_ms() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Removes a task's handle from the engine when the task ends, however it ends.
struct TaskGuard {
    inner: Arc<Inner>,
    id: u64,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        self.inner.st().tasks.remove(&self.id);
    }
}

impl Inner {
    pub fn st(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock cannot leave `State` half-written: every critical
        // section is a plain read or assignment.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn emit(&self, event: Event) {
        // No subscriber is fine.
        let _ = self.events.send(event);
    }

    pub fn alloc_id(&self) -> u64 {
        let mut st = self.st();
        st.next_id += 1;
        st.next_id
    }

    /// Runs `make(id)` as a task the engine owns. None once the engine is closing.
    pub fn spawn_task<F>(self: &Arc<Self>, make: impl FnOnce(u64) -> F) -> Option<u64>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let id = self.alloc_id();
        self.spawn_with(id, make(id)).then_some(id)
    }

    /// Runs `fut` as the task `id` (from `alloc_id`). False once the engine is closing.
    pub fn spawn_with<F>(self: &Arc<Self>, id: u64, fut: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut st = self.st();
        if st.closing {
            return false;
        }
        let guard = TaskGuard {
            inner: self.clone(),
            id,
        };
        let handle = tokio::spawn(async move {
            let _guard = guard;
            fut.await;
        });
        st.tasks.insert(id, handle);
        true
    }

    pub fn abort_task(&self, id: u64) {
        if let Some(h) = self.st().tasks.get(&id) {
            h.abort();
        }
    }

    pub fn bump_accounts(&self) {
        self.accounts_gen.send_modify(|g| *g += 1);
        self.sched.notify_one();
    }

    // ------------------------------------------------------------ thread access

    pub fn thread(&self, id: &ThreadId) -> Option<Thread> {
        self.st().threads.get(id).map(|rt| rt.thread.clone())
    }

    pub fn require_thread(&self, id: &ThreadId) -> Result<Thread> {
        self.thread(id).ok_or(Error::NotFound("thread"))
    }

    pub fn internal(&self, id: &ThreadId) -> ThreadInternal {
        self.st()
            .threads
            .get(id)
            .map(|rt| rt.internal.clone())
            .unwrap_or_default()
    }

    pub fn project_of(&self, thread: &Thread) -> Result<Project> {
        self.st()
            .projects
            .get(&thread.project_id)
            .cloned()
            .ok_or(Error::NotFound("project"))
    }

    pub fn gate(&self, id: &ThreadId) -> Result<Arc<tokio::sync::Mutex<()>>> {
        self.st()
            .threads
            .get(id)
            .map(|rt| rt.gate.clone())
            .ok_or(Error::NotFound("thread"))
    }

    fn journal(&self, id: &ThreadId) -> Option<Arc<tokio::sync::Mutex<()>>> {
        self.st().threads.get(id).map(|rt| rt.journal.clone())
    }

    /// Changes the in-memory thread. Call `save` afterwards to make it durable and visible.
    pub fn mutate<T>(&self, id: &ThreadId, f: impl FnOnce(&mut Thread) -> T) -> Option<T> {
        let mut st = self.st();
        let rt = st.threads.get_mut(id)?;
        let out = f(&mut rt.thread);
        rt.thread.updated_at = now_ms();
        Some(out)
    }

    pub fn mutate_internal<T>(
        &self,
        id: &ThreadId,
        f: impl FnOnce(&mut ThreadInternal) -> T,
    ) -> Option<T> {
        let mut st = self.st();
        st.threads.get_mut(id).map(|rt| f(&mut rt.internal))
    }

    /// Hands a command to the thread's run. Checking that the run still takes commands and
    /// sending happen under one lock, so the run's last look at its queue cannot miss it.
    pub fn send_to_run(&self, id: &ThreadId, cmd: RunCmd) -> Handoff {
        let mut st = self.st();
        let Some(rt) = st.threads.get_mut(id) else {
            return Handoff::NoRun;
        };
        let Some(run) = rt.run.as_ref() else {
            return Handoff::NoRun;
        };
        if run.ending {
            return Handoff::Ending(run.done.clone());
        }
        let message = matches!(cmd, RunCmd::Send(_)) && rt.thread.stage.is_none();
        match run.cmds.try_send(cmd) {
            Ok(()) => {
                // A turn that is on its way counts as running for whoever asks (switching the
                // project folder's branch): the run itself says so only a moment later, after
                // it has found a slot. Done under the lock the run needs to say it.
                if message && !matches!(rt.thread.status, Status::Running | Status::Queued) {
                    rt.thread.status = Status::Queued;
                    rt.thread.note = Note::Starting;
                }
                Handoff::Taken
            }
            Err(mpsc::error::TrySendError::Full(_)) => Handoff::Full,
            Err(mpsc::error::TrySendError::Closed(_)) => Handoff::Ending(run.done.clone()),
        }
    }

    /// Called by a run when it leaves its main loop (true) or decides to go on (false).
    pub fn set_ending(&self, id: &ThreadId, ending: bool) {
        if let Some(run) = self.st().threads.get_mut(id).and_then(|rt| rt.run.as_mut()) {
            run.ending = ending;
        }
    }

    pub fn set_busy(&self, id: &ThreadId, busy: bool) {
        if let Some(rt) = self.st().threads.get_mut(id) {
            rt.busy = busy;
        }
    }

    // ------------------------------------------------------------- saving

    /// Writes the newest state of the thread, then tells the subscribers.
    pub async fn save(&self, id: &ThreadId) -> Result<()> {
        let Some(journal) = self.journal(id) else {
            return Ok(()); // deleted meanwhile
        };
        let _order = journal.lock().await;
        let Some(thread) = self.thread(id) else {
            return Ok(());
        };
        self.store.upsert_thread(&thread).await?;
        self.emit(Event::Thread {
            thread: Box::new(thread),
        });
        Ok(())
    }

    pub async fn save_internal(&self, id: &ThreadId) -> Result<()> {
        let Some(journal) = self.journal(id) else {
            return Ok(());
        };
        let _order = journal.lock().await;
        let internal = self.internal(id);
        if self.thread(id).is_some() {
            self.store.set_thread_internal(id, &internal).await?;
        }
        Ok(())
    }

    /// Sets status and note, saving only when something changed.
    pub async fn set_status(&self, id: &ThreadId, status: Status, note: Note) -> Result<()> {
        let changed = self
            .mutate(id, |t| {
                let changed = t.status != status || t.note != note;
                t.status = status;
                t.note = note;
                changed
            })
            .unwrap_or(false);
        if changed {
            self.save(id).await?;
        }
        Ok(())
    }

    /// Inserts an item and tells the subscribers. The thread is saved with it, so a status
    /// and its explanation always land together.
    pub async fn add_item(&self, id: &ThreadId, body: ItemBody) -> Result<Item> {
        let Some(journal) = self.journal(id) else {
            return Err(Error::NotFound("thread"));
        };
        let _order = journal.lock().await;
        let thread = self.require_thread(id)?;
        let item = self
            .store
            .save_thread_with_item(
                &thread,
                ItemChange::Insert {
                    body,
                    created_at: now_ms(),
                },
            )
            .await?;
        self.emit(Event::Thread {
            thread: Box::new(thread),
        });
        self.emit(Event::Item { item: item.clone() });
        Ok(item)
    }

    /// Replaces an item's body, saved and sent.
    pub async fn replace_item(&self, item: &Item) -> Result<()> {
        let Some(journal) = self.journal(&item.thread_id) else {
            return Ok(());
        };
        let _order = journal.lock().await;
        self.store.update_item(item).await?;
        self.emit(Event::Item { item: item.clone() });
        Ok(())
    }

    // ------------------------------------------------------------ accounts

    /// Keeps the runtime `in_use` of the account the store just rewrote.
    pub fn merge_account(&self, mut account: Account) -> Account {
        let mut st = self.st();
        if let Some(old) = st.accounts.get(&account.id) {
            account.in_use = old.in_use;
        }
        st.accounts.insert(account.id.clone(), account.clone());
        account
    }

    pub fn emit_account(&self, account: &Account) {
        self.emit(Event::Account {
            account: account.clone(),
        });
    }
}

impl Engine {
    /// Opens with the real home folder: what the app does.
    pub async fn open(config: EngineConfig) -> Result<Self> {
        Self::open_with(config, EngineOptions::default()).await
    }

    /// Fast: nothing here waits for a program. Looking for the programs, checking the
    /// accounts and reading the models go on in the background and end with `Reload`.
    pub async fn open_with(config: EngineConfig, opts: EngineOptions) -> Result<Self> {
        let store = Store::open(&config.data_dir).await?;
        let mut accounts = Accounts::new(store.clone(), config.keychain);
        if let Some(home) = &opts.home {
            accounts = accounts.with_home(home.clone());
        }
        accounts = accounts.with_login_timeout(opts.login_timeout);
        let now = now_ms();
        store.mark_interrupted(now).await?;
        let settings = store.load_snapshot().await?.settings;
        let days = match settings.keep_done {
            KeepDone::Forever => None,
            KeepDone::Days90 => Some(90),
            KeepDone::Days30 => Some(30),
        };
        if let Some(days) = days {
            store.prune_done(days, now).await?;
        }
        let snap = store.load_snapshot().await?;
        let mut threads = BTreeMap::new();
        for thread in snap.threads {
            let internal = store.thread_internal(&thread.id).await?;
            threads.insert(thread.id.clone(), Rt::new(thread, internal));
        }
        let state = State {
            projects: snap
                .projects
                .into_iter()
                .map(|p| (p.id.clone(), p))
                .collect(),
            removing: HashSet::new(),
            accounts: snap
                .accounts
                .into_iter()
                .map(|mut a| {
                    a.in_use = 0;
                    (a.id.clone(), a)
                })
                .collect(),
            threads,
            settings: snap.settings,
            board: snap.board,
            project_boards: snap.project_boards,
            programs: Vec::new(),
            queue: Vec::new(),
            tasks: HashMap::new(),
            next_id: 1,
            logins: HashMap::new(),
            terminals: HashMap::new(),
            watcher: None,
            limit_timers: HashMap::new(),
            folders: HashMap::new(),
            updating: HashSet::new(),
            closing: false,
        };
        let inner = Arc::new(Inner {
            events: broadcast::channel(EVENT_CAPACITY).0,
            store,
            accounts,
            data_dir: config.data_dir,
            opts,
            state: Mutex::new(state),
            sched: tokio::sync::Notify::new(),
            accounts_gen: watch::channel(0).0,
            fetches: placement::Fetches::default(),
        });
        let engine = Self { inner };
        engine.start_background().await;
        Ok(engine)
    }

    /// A receiver that lags must read the snapshot again, as if it got `Reload`.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    /// Agents working right now (a turn or a board stage), not idle sessions or waiting
    /// threads. The shell uses it to choose between tray and exit.
    pub fn running_agents(&self) -> usize {
        self.inner
            .st()
            .threads
            .values()
            .filter(|rt| rt.busy)
            .count()
    }

    /// Ends every agent and terminal within about five seconds and closes the database.
    /// Threads that were running stay marked as running, so the next start shows them as
    /// interrupted, the same as after a crash.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        let runs: Vec<_> = {
            let mut st = inner.st();
            st.closing = true;
            st.threads
                .values()
                .filter_map(|rt| rt.run.as_ref().map(|r| (r.cmds.clone(), r.done.clone())))
                .collect()
        };
        let terminals: Vec<_> = inner.st().terminals.drain().map(|(_, t)| t).collect();
        // Terminals do not depend on the runs, so both end at once: the whole shutdown
        // stays under the few seconds the shell allows.
        let close_terminals = async {
            let mut set = tokio::task::JoinSet::new();
            for terminal in terminals {
                set.spawn(terminal.close());
            }
            while set.join_next().await.is_some() {}
        };
        let end_runs = async {
            let graceful = async {
                for (cmds, _) in &runs {
                    let _ = cmds.try_send(RunCmd::Close);
                }
                for (_, mut done) in runs.clone() {
                    let _ = done.wait_for(|d| *d).await;
                }
            };
            let _ = tokio::time::timeout(RUN_GRACE, graceful).await;
            // Whatever is left (a stuck run, timers, logins, watchers) is cancelled at
            // once; dropping a `Session` kills its process tree.
            let handles: Vec<_> = inner.st().tasks.drain().map(|(_, h)| h).collect();
            for handle in &handles {
                handle.abort();
            }
            for handle in handles {
                let _ = handle.await;
            }
        };
        tokio::join!(close_terminals, end_runs);
        let _ = inner.store.clone().close().await;
    }
}
