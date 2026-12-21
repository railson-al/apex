//! Synchronous SQLite layer. Only the store thread ever touches a `Db`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{ItemChange, ThreadInternal};
use crate::accounts::StoredAccount;
use crate::error::{Error, Result};
use crate::model::{
    Account, AccountId, BoardConfig, Item, ItemBody, ItemId, Millis, Note, Project, ProjectId,
    Settings, Snapshot, Status, Thread, ThreadId,
};

/// One entry per released migration. Never edit a released one: add a file.
const MIGRATIONS: &[&str] = &[include_str!("migrations/0001_init.sql")];
const DB_FILE: &str = "apex.db";
const DAY_MS: i64 = 86_400_000;

pub(super) struct Db {
    pub(super) conn: Connection,
    pub(super) dir: PathBuf,
}

pub(super) fn db_path(dir: &Path) -> PathBuf {
    dir.join(DB_FILE)
}

fn open_conn(dir: &Path) -> Result<Connection> {
    let path = db_path(dir);
    let damaged = |e: rusqlite::Error| match &e {
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) =>
        {
            Error::Invalid(format!(
                "{} is damaged or is not an Apex database; it was left untouched",
                path.display()
            ))
        }
        _ => Error::Sqlite(e),
    };
    let conn = Connection::open(&path).map_err(damaged)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // NORMAL in WAL mode: a commit is in the WAL file (the OS has it) when it returns, so a
    // killed app loses nothing. Only a power cut can drop the last commits, never corrupt
    // the file. FULL would add an fsync to every 100 ms batch of agent text.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
    )
    .map_err(damaged)?;
    migrate(&conn, &path).map_err(|e| match e {
        Error::Sqlite(e) => damaged(e),
        other => other,
    })?;
    Ok(conn)
}

fn migrate(conn: &Connection, path: &Path) -> Result<()> {
    let version =
        usize::try_from(conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?)
            .unwrap_or(usize::MAX);
    if version > MIGRATIONS.len() {
        return Err(Error::Invalid(format!(
            "{} was written by a newer Apex (schema {version}, this one knows {})",
            path.display(),
            MIGRATIONS.len()
        )));
    }
    if version == 0 {
        let foreign: bool =
            conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master)", [], |r| {
                r.get(0)
            })?;
        if foreign {
            return Err(Error::Invalid(format!(
                "{} is a database of another program; it was left untouched",
                path.display()
            )));
        }
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(
            None,
            "user_version",
            i64::try_from(i + 1).unwrap_or(i64::MAX),
        )?;
        tx.commit()?;
    }
    Ok(())
}

pub(super) fn json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

/// The text of a unit-variant enum, as serde writes it.
fn text<T: Serialize>(value: &T) -> Result<String> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(s) => Ok(s),
        _ => Err(Error::Invalid("enum is not a plain string".into())),
    }
}

/// Reads one stored value. A value this version does not understand (written by a newer
/// one) is skipped with a warning: never a crash, never a deletion.
pub(super) fn decode<T: DeserializeOwned>(table: &str, id: &str, data: &str) -> Option<T> {
    serde_json::from_str(data)
        .inspect_err(
            |e| tracing::warn!(table, id, error = %e, "skipping row this version cannot read"),
        )
        .ok()
}

fn id_data(conn: &Connection, sql: &str) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(sql)?;
    Ok(stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn item_from_row(row: &Row<'_>) -> rusqlite::Result<Option<Item>> {
    let (id, thread_id, data): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(4)?);
    Ok(decode::<ItemBody>("items", &id, &data).map(|body| Item {
        id: ItemId(id),
        thread_id: ThreadId(thread_id),
        seq: row.get(2).unwrap_or_default(),
        created_at: row.get(3).unwrap_or_default(),
        body,
    }))
}

/// Column order `item_from_row` expects.
pub(super) const ITEM_COLUMNS: &str = "id, thread_id, seq, created_at, data";

impl Db {
    pub(super) fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            conn: open_conn(dir)?,
            dir: dir.to_owned(),
        })
    }

    pub(super) fn checkpoint(&self) -> Result<()> {
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    // ------------------------------------------------------------------ load

    /// `programs` is the engine's to fill.
    pub(super) fn snapshot(&self) -> Result<Snapshot> {
        let mut board = None;
        let mut project_boards = BTreeMap::new();
        for (scope, data) in id_data(&self.conn, "SELECT scope, data FROM boards")? {
            let Some(config) = decode::<BoardConfig>("boards", &scope, &data) else {
                continue;
            };
            if scope.is_empty() {
                board = Some(config);
            } else {
                project_boards.insert(ProjectId(scope), config);
            }
        }
        Ok(Snapshot {
            projects: self.projects()?,
            accounts: self.accounts()?.into_iter().map(|a| a.account).collect(),
            threads: self.threads()?,
            settings: self.settings()?,
            board,
            project_boards,
            programs: Vec::new(),
        })
    }

    pub(super) fn projects(&self) -> Result<Vec<Project>> {
        Ok(
            id_data(&self.conn, "SELECT id, data FROM projects ORDER BY rowid")?
                .into_iter()
                .filter_map(|(id, data)| decode("projects", &id, &data))
                .collect(),
        )
    }

    pub(super) fn threads(&self) -> Result<Vec<Thread>> {
        Ok(id_data(
            &self.conn,
            "SELECT id, data FROM threads ORDER BY created_at, rowid",
        )?
        .into_iter()
        .filter_map(|(id, data)| decode("threads", &id, &data))
        .collect())
    }

    pub(super) fn settings(&self) -> Result<Settings> {
        let data: Option<String> = self
            .conn
            .query_row("SELECT data FROM settings WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        Ok(data
            .and_then(|d| decode("settings", "1", &d))
            .unwrap_or_default())
    }

    pub(super) fn accounts(&self) -> Result<Vec<StoredAccount>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, config_dir, data FROM accounts ORDER BY rowid")?;
        let all = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all
            .into_iter()
            .filter_map(|(id, dir, data)| {
                decode::<Account>("accounts", &id, &data).map(|account| StoredAccount {
                    account,
                    config_dir: dir.into(),
                })
            })
            .collect())
    }

    // ---------------------------------------------------------------- upserts
    // `ON CONFLICT DO UPDATE`, never `REPLACE`: replacing a thread would cascade-delete its items.

    pub(super) fn upsert_project(&self, p: &Project) -> Result<()> {
        self.conn.execute(
            "INSERT INTO projects (id, data) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET data = excluded.data",
            params![p.id.0, json(p)?],
        )?;
        Ok(())
    }

    pub(super) fn upsert_account(&self, a: &StoredAccount) -> Result<()> {
        // `in_use` is runtime state.
        let mut account = a.account.clone();
        account.in_use = 0;
        self.conn.execute(
            "INSERT INTO accounts (id, config_dir, data) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET config_dir = excluded.config_dir, data = excluded.data",
            params![
                account.id.0,
                a.config_dir.to_string_lossy(),
                json(&account)?
            ],
        )?;
        Ok(())
    }

    pub(super) fn upsert_thread(&self, t: &Thread) -> Result<()> {
        self.conn.execute(
            "INSERT INTO threads (id, project_id, status, stage, position, created_at, updated_at, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET
                project_id = excluded.project_id, status = excluded.status, stage = excluded.stage,
                position = excluded.position, updated_at = excluded.updated_at, data = excluded.data",
            params![
                t.id.0,
                t.project_id.0,
                text(&t.status)?,
                t.stage.as_ref().map(text).transpose()?,
                t.position,
                t.created_at,
                t.updated_at,
                json(t)?
            ],
        )?;
        Ok(())
    }

    pub(super) fn set_settings(&self, s: &Settings) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (id, data) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET data = excluded.data",
            [json(s)?],
        )?;
        Ok(())
    }

    pub(super) fn set_board(
        &self,
        scope: Option<&ProjectId>,
        config: Option<&BoardConfig>,
    ) -> Result<()> {
        let scope = scope.map_or("", |p| p.0.as_str());
        match config {
            Some(c) => self.conn.execute(
                "INSERT INTO boards (scope, data) VALUES (?1, ?2)
                 ON CONFLICT (scope) DO UPDATE SET data = excluded.data",
                params![scope, json(c)?],
            )?,
            None => self
                .conn
                .execute("DELETE FROM boards WHERE scope = ?1", [scope])?,
        };
        Ok(())
    }

    // ---------------------------------------------------------------- deletes

    pub(super) fn delete_account(&self, id: &AccountId) -> Result<()> {
        self.conn
            .execute("DELETE FROM accounts WHERE id = ?1", [&id.0])?;
        Ok(())
    }

    /// Items go with the thread (foreign key). Returns the ids so the caller can drop their logs.
    pub(super) fn delete_project(&self, id: &ProjectId) -> Result<Vec<ThreadId>> {
        let ids = self.thread_ids(
            "SELECT id FROM threads WHERE project_id = ?1",
            params![id.0],
        )?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM boards WHERE scope = ?1", [&id.0])?;
        tx.execute("DELETE FROM projects WHERE id = ?1", [&id.0])?;
        tx.commit()?;
        Ok(ids)
    }

    pub(super) fn delete_thread(&self, id: &ThreadId) -> Result<()> {
        self.conn
            .execute("DELETE FROM threads WHERE id = ?1", [&id.0])?;
        Ok(())
    }

    fn thread_ids(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<ThreadId>> {
        let mut stmt = self.conn.prepare(sql)?;
        Ok(stmt
            .query_map(p, |r| r.get::<_, String>(0).map(ThreadId))?
            .collect::<rusqlite::Result<_>>()?)
    }

    // ------------------------------------------------------ thread internals

    pub(super) fn set_running(&self, id: &ThreadId, running: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE threads SET running = ?2 WHERE id = ?1",
            params![id.0, running],
        )?;
        Ok(())
    }

    pub(super) fn internal(&self, id: &ThreadId) -> Result<ThreadInternal> {
        let data: Option<String> = self
            .conn
            .query_row("SELECT internal FROM threads WHERE id = ?1", [&id.0], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(data
            .and_then(|d| decode("threads.internal", &id.0, &d))
            .unwrap_or_default())
    }

    pub(super) fn set_internal(&self, id: &ThreadId, internal: &ThreadInternal) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE threads SET internal = ?2 WHERE id = ?1",
            params![id.0, json(internal)?],
        )?;
        if n == 0 {
            return Err(Error::NotFound("thread"));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ items

    pub(super) fn insert_item(
        &self,
        thread: &ThreadId,
        body: ItemBody,
        created_at: Millis,
    ) -> Result<Item> {
        let seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM items WHERE thread_id = ?1",
            [&thread.0],
            |r| r.get(0),
        )?;
        let item = Item {
            id: ItemId::generate(),
            thread_id: thread.clone(),
            seq,
            created_at,
            body,
        };
        self.conn.execute(
            "INSERT INTO items (id, thread_id, seq, created_at, data) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![item.id.0, thread.0, seq, created_at, json(&item.body)?],
        )?;
        Ok(item)
    }

    pub(super) fn update_item(&self, item: &Item) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE items SET data = ?2 WHERE id = ?1",
            params![item.id.0, json(&item.body)?],
        )?;
        if n == 0 {
            return Err(Error::NotFound("item"));
        }
        Ok(())
    }

    /// Adds to the end of an Agent item's text inside SQLite, so the caller does not
    /// resend the whole message for every 100 ms batch.
    pub(super) fn append_text(&self, id: &ItemId, more: &str) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE items SET data = json_set(data, '$.text', json_extract(data, '$.text') || ?2)
             WHERE id = ?1 AND json_extract(data, '$.type') = 'agent'",
            params![id.0, more],
        )?;
        if n == 0 {
            return Err(Error::NotFound("agent item"));
        }
        Ok(())
    }

    /// Up to `limit` items with `seq` below `before` (all when `None`), oldest first.
    pub(super) fn page_items(
        &self,
        thread: &ThreadId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM items
             WHERE thread_id = ?1 AND (?2 IS NULL OR seq < ?2) ORDER BY seq DESC LIMIT ?3"
        ))?;
        let mut items = stmt
            .query_map(params![thread.0, before, limit], item_from_row)?
            .filter_map(|r| r.transpose())
            .collect::<rusqlite::Result<Vec<_>>>()?;
        items.reverse();
        Ok(items)
    }

    /// Thread and item land together or not at all.
    pub(super) fn save_thread_with_item(
        &self,
        thread: &Thread,
        change: ItemChange,
    ) -> Result<Item> {
        let tx = self.conn.unchecked_transaction()?;
        self.upsert_thread(thread)?;
        let item = match change {
            ItemChange::Insert { body, created_at } => {
                self.insert_item(&thread.id, body, created_at)?
            }
            ItemChange::Update(item) => {
                self.update_item(&item)?;
                item
            }
        };
        tx.commit()?;
        Ok(item)
    }

    // ------------------------------------------------------------ housekeeping

    /// Removes Done threads untouched for `days`. Running, queued and waiting ones are
    /// never Done, and a thread with a live agent is skipped as well.
    pub(super) fn prune_done(&self, days: u32, now: Millis) -> Result<Vec<ThreadId>> {
        let cutoff = now.saturating_sub(i64::from(days).saturating_mul(DAY_MS));
        let ids = self.thread_ids(
            "SELECT id FROM threads WHERE status = ?1 AND running = 0 AND updated_at < ?2",
            params![text(&Status::Done)?, cutoff],
        )?;
        let tx = self.conn.unchecked_transaction()?;
        for id in &ids {
            tx.execute("DELETE FROM threads WHERE id = ?1", [&id.0])?;
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Threads whose agent was alive when the app died now wait for the user.
    pub(super) fn mark_interrupted(&self, now: Millis) -> Result<Vec<Thread>> {
        let ids = self.thread_ids(
            "SELECT id FROM threads WHERE running = 1 OR status = ?1",
            [text(&Status::Running)?],
        )?;
        let tx = self.conn.unchecked_transaction()?;
        let mut out = Vec::new();
        for id in ids {
            let data: String =
                tx.query_row("SELECT data FROM threads WHERE id = ?1", [&id.0], |r| {
                    r.get(0)
                })?;
            if let Some(mut thread) = decode::<Thread>("threads", &id.0, &data) {
                thread.status = Status::NeedsYou;
                thread.note = Note::Interrupted;
                thread.updated_at = now;
                self.upsert_thread(&thread)?;
                out.push(thread);
            }
            tx.execute("UPDATE threads SET running = 0 WHERE id = ?1", [&id.0])?;
        }
        tx.commit()?;
        Ok(out)
    }

    /// Closes the database, removes its files and opens a new empty one.
    pub(super) fn reset(&mut self) -> Result<()> {
        // Dropping the old connection closes the real files.
        drop(std::mem::replace(
            &mut self.conn,
            Connection::open_in_memory()?,
        ));
        let path = db_path(&self.dir);
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            match std::fs::remove_file(&name) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        self.conn = open_conn(&self.dir)?;
        Ok(())
    }
}
