//! Everything the app remembers: SQLite for conversations and settings, compressed files
//! for raw agent output.
//!
//! One dedicated thread owns the connection and takes jobs from a bounded channel, so the
//! async runtime never waits on the disk. `Store` is a cheap handle to that thread. The
//! thread ends when the last handle is dropped. Every write is committed before its method
//! returns, so an event saved here may be sent to the UI.

mod data;
mod db;
mod rawlog;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::accounts::StoredAccount;
use crate::error::{Error, Result};
use crate::model::{
    AccountId, AgentStage, BoardConfig, DataUsage, Item, ItemBody, ItemId, Millis, Project,
    ProjectId, Settings, Snapshot, Thread, ThreadId,
};
use db::Db;
pub use rawlog::RawLog;

/// Raw logs older than this are deleted when the store opens.
const LOG_MAX_AGE: Duration = Duration::from_secs(30 * 86_400);
const QUEUE: usize = 256;

/// `Some` ends the thread: it drops the connection, then fires the returned sender.
type Job = Box<dyn FnOnce(&mut Db) -> Option<oneshot::Sender<()>> + Send>;

pub(crate) fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

/// What the engine keeps per thread that `model::Thread` does not carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadInternal {
    pub stages: BTreeMap<AgentStage, StageRecord>,
    /// The stage whose provider session may be resumed (set while its agent runs and
    /// after it was interrupted).
    pub resumable: Option<AgentStage>,
    /// The session of a loose conversation (a thread with no stage).
    pub chat: StageRecord,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StageRecord {
    /// The provider's own session id, for `resume`.
    pub session_id: Option<String>,
    /// The account that session belongs to: only that account's folder can resume it.
    pub account: Option<AccountId>,
    /// What the stage handed to the next one (research, plan, summary).
    pub output: Option<String>,
}

/// The item half of `Store::save_thread_with_item`.
#[derive(Debug, Clone)]
pub enum ItemChange {
    /// A new item at the end of the thread.
    Insert {
        body: ItemBody,
        created_at: Millis,
    },
    Update(Item),
}

#[derive(Clone, Debug)]
pub struct Store {
    tx: mpsc::Sender<Job>,
    data_dir: Arc<Path>,
}

impl Store {
    /// Opens (creating and migrating) the database in `data_dir`. Fails, leaving the file
    /// alone, when it is damaged or made by a newer version. Raw logs older than 30 days go.
    pub async fn open(data_dir: impl Into<PathBuf>) -> Result<Self> {
        let dir: PathBuf = data_dir.into();
        let (tx, mut rx) = mpsc::channel::<Job>(QUEUE);
        let (ready_tx, ready_rx) = oneshot::channel();
        let thread_dir = dir.clone();
        std::thread::Builder::new()
            .name("apex-store".into())
            .spawn(move || {
                let mut db = match Db::open(&thread_dir) {
                    Ok(db) => db,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                rawlog::prune_logs(&logs_dir(&thread_dir), LOG_MAX_AGE, SystemTime::now());
                let mut closed = None;
                while let Some(job) = rx.blocking_recv() {
                    if let Some(done) = job(&mut db) {
                        closed = Some(done);
                        break;
                    }
                }
                // Dropped before the signal, so a caller that saw `close` resolve knows the
                // file is no longer open here.
                drop(db);
                if let Some(done) = closed {
                    let _ = done.send(());
                }
            })?;
        ready_rx.await.map_err(|_| closed())??;
        Ok(Self {
            tx,
            data_dir: dir.into(),
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Db) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        let job: Job = Box::new(move |db| {
            let _ = tx.send(f(db));
            None
        });
        self.tx.send(job).await.map_err(|_| closed())?;
        rx.await.map_err(|_| closed())?
    }

    /// Moves the write-ahead log into the database file. Writes are already durable
    /// without it; call it when the app exits to leave one clean file. Resolves once the
    /// connection is closed. Clones of this handle stay valid to hold but every later call
    /// on them fails with "the store is closed"; jobs they queued before `close` still run.
    pub async fn close(self) -> Result<()> {
        let (result_tx, result_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        let job: Job = Box::new(move |db| {
            let _ = result_tx.send(db.checkpoint());
            Some(done_tx)
        });
        self.tx.send(job).await.map_err(|_| closed())?;
        let result = result_rx.await.map_err(|_| closed())?;
        // Err only if the thread died; either way the connection is gone.
        let _ = done_rx.await;
        result
    }

    // ------------------------------------------------------------------ read

    /// Everything but `programs`, which the engine fills.
    pub async fn load_snapshot(&self) -> Result<Snapshot> {
        self.run(|db| db.snapshot()).await
    }

    pub async fn accounts(&self) -> Result<Vec<StoredAccount>> {
        self.run(|db| db.accounts()).await
    }

    pub async fn account(&self, id: &AccountId) -> Result<Option<StoredAccount>> {
        let id = id.clone();
        Ok(self
            .run(|db| db.accounts())
            .await?
            .into_iter()
            .find(|a| a.account.id == id))
    }

    // ----------------------------------------------------------------- write

    pub async fn upsert_project(&self, project: &Project) -> Result<()> {
        let project = project.clone();
        self.run(move |db| db.upsert_project(&project)).await
    }

    /// Deletes the project, its threads, their items and logs, and its board rules.
    pub async fn delete_project(&self, id: &ProjectId) -> Result<()> {
        let (id, dir) = (id.clone(), self.data_dir.clone());
        self.run(move |db| {
            for thread in db.delete_project(&id)? {
                remove_log(&dir, &thread);
            }
            Ok(())
        })
        .await
    }

    pub async fn upsert_account(&self, account: &StoredAccount) -> Result<()> {
        let account = account.clone();
        self.run(move |db| db.upsert_account(&account)).await
    }

    pub async fn delete_account(&self, id: &AccountId) -> Result<()> {
        let id = id.clone();
        self.run(move |db| db.delete_account(&id)).await
    }

    /// Keeps what `set_running` and `set_thread_internal` stored. The project must exist.
    pub async fn upsert_thread(&self, thread: &Thread) -> Result<()> {
        let thread = thread.clone();
        self.run(move |db| db.upsert_thread(&thread)).await
    }

    /// Removes the thread, its items and its raw log.
    pub async fn delete_thread(&self, id: &ThreadId) -> Result<()> {
        let (id, dir) = (id.clone(), self.data_dir.clone());
        self.run(move |db| {
            db.delete_thread(&id)?;
            remove_log(&dir, &id);
            Ok(())
        })
        .await
    }

    /// An agent process of the thread is alive (or not). Whatever is still alive when the
    /// app dies is what `mark_interrupted` finds.
    pub async fn set_running(&self, id: &ThreadId, running: bool) -> Result<()> {
        let id = id.clone();
        self.run(move |db| db.set_running(&id, running)).await
    }

    /// Default (empty) for a thread with nothing saved yet.
    pub async fn thread_internal(&self, id: &ThreadId) -> Result<ThreadInternal> {
        let id = id.clone();
        self.run(move |db| db.internal(&id)).await
    }

    pub async fn set_thread_internal(
        &self,
        id: &ThreadId,
        internal: &ThreadInternal,
    ) -> Result<()> {
        let (id, internal) = (id.clone(), internal.clone());
        self.run(move |db| db.set_internal(&id, &internal)).await
    }

    pub async fn save_settings(&self, settings: &Settings) -> Result<()> {
        let settings = settings.clone();
        self.run(move |db| db.set_settings(&settings)).await
    }

    /// `project: None` is the default rules. `config: None` removes the set (a project
    /// then follows the default).
    pub async fn save_board(
        &self,
        project: Option<&ProjectId>,
        config: Option<&BoardConfig>,
    ) -> Result<()> {
        let (project, config) = (project.cloned(), config.cloned());
        self.run(move |db| db.set_board(project.as_ref(), config.as_ref()))
            .await
    }

    // ----------------------------------------------------------------- items

    /// Appends an item with the next `seq` of the thread.
    pub async fn insert_item(
        &self,
        thread: &ThreadId,
        body: ItemBody,
        created_at: Millis,
    ) -> Result<Item> {
        let thread = thread.clone();
        self.run(move |db| db.insert_item(&thread, body, created_at))
            .await
    }

    pub async fn update_item(&self, item: &Item) -> Result<()> {
        let item = item.clone();
        self.run(move |db| db.update_item(&item)).await
    }

    /// Adds text to the end of an Agent item inside SQLite. `NotFound` for any other item.
    pub async fn append_text(&self, item: &ItemId, text: &str) -> Result<()> {
        let (item, text) = (item.clone(), text.to_owned());
        self.run(move |db| db.append_text(&item, &text)).await
    }

    /// The `limit` newest items with `seq` below `before` (all when `None`), oldest first.
    pub async fn page_items(
        &self,
        thread: &ThreadId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Item>> {
        let thread = thread.clone();
        self.run(move |db| db.page_items(&thread, before, limit))
            .await
    }

    /// Saves the thread and adds or replaces one of its items in one transaction.
    pub async fn save_thread_with_item(&self, thread: &Thread, change: ItemChange) -> Result<Item> {
        let thread = thread.clone();
        self.run(move |db| db.save_thread_with_item(&thread, change))
            .await
    }

    // ----------------------------------------------------------- housekeeping

    /// Deletes Done threads not touched for `days` (and their logs). Threads that are
    /// running, queued or waiting for the user are never Done, so they never go.
    pub async fn prune_done(&self, days: u32, now: Millis) -> Result<Vec<ThreadId>> {
        let dir = self.data_dir.clone();
        self.run(move |db| {
            let gone = db.prune_done(days, now)?;
            gone.iter().for_each(|id| remove_log(&dir, id));
            Ok(gone)
        })
        .await
    }

    /// Call once at startup. Threads that had a live agent (or showed Running) now need
    /// the user, with the note `Interrupted`. Returns them so the UI can be told.
    pub async fn mark_interrupted(&self, now: Millis) -> Result<Vec<Thread>> {
        self.run(move |db| db.mark_interrupted(now)).await
    }

    // ------------------------------------------------------------------ logs

    pub async fn raw_log(&self, thread: &ThreadId) -> Result<RawLog> {
        RawLog::open(&self.data_dir, thread).await
    }

    // ------------------------------------------------------------------ data

    /// `merged_worktrees` are the folders of merged tasks, known to the caller.
    pub async fn data_usage(&self, merged_worktrees: Vec<PathBuf>) -> Result<DataUsage> {
        let dir = self.data_dir.clone();
        tokio::task::spawn_blocking(move || data::usage(&dir, &merged_worktrees))
            .await
            .map_err(|e| Error::Invalid(e.to_string()))
    }

    /// Writes one JSON file with no key and no credential. All or nothing.
    pub async fn export_data(&self, path: &Path) -> Result<()> {
        let path = path.to_owned();
        self.run(move |db| data::export(db, &path)).await
    }

    /// Removes the database content, raw logs and managed account folders. A default
    /// folder (`~/.claude`, `~/.codex`) and repositories stay. The store keeps working,
    /// empty. Returns the removed accounts: wipe their keys from the keychain.
    pub async fn delete_all_data(&self) -> Result<Vec<AccountId>> {
        self.run(data::delete_all).await
    }
}

fn closed() -> Error {
    Error::Invalid("the store is closed".into())
}

fn remove_log(data_dir: &Path, thread: &ThreadId) {
    if let Err(e) = std::fs::remove_file(rawlog::log_path(data_dir, thread))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, "could not delete a raw log");
    }
}
