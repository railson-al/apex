//! Disk use, export and "delete everything".

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use super::db::{Db, ITEM_COLUMNS, db_path, item_from_row};
use super::logs_dir;
use crate::accounts::remove_managed_dir;
use crate::error::{Error, Result};
use crate::model::{Account, AccountId, DataUsage};

const EXPORT_VERSION: u32 = 1;

fn size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|e| size(&e.path())).sum())
        .unwrap_or(0)
}

/// Sizes in bytes. Symlinks count as themselves, never as what they point to.
pub(super) fn usage(dir: &Path, merged_worktrees: &[PathBuf]) -> DataUsage {
    let db = db_path(dir);
    let conversations = ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = db.clone().into_os_string();
            name.push(suffix);
            size(Path::new(&name))
        })
        .sum();
    DataUsage {
        conversations,
        logs: size(&logs_dir(dir)),
        merged_worktrees: merged_worktrees.iter().map(|p| size(p)).sum(),
    }
}

/// One JSON file: projects, threads (loose conversations), tasks (threads on the board),
/// their items, settings, board rules and accounts. Accounts are the public model, so
/// no key, no credential and no folder is in it. Written beside the target, then renamed.
pub(super) fn export(db: &Db, target: &Path) -> Result<()> {
    let name = target
        .file_name()
        .ok_or_else(|| Error::Invalid("export path has no file name".into()))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".tmp");
    let tmp = target.with_file_name(tmp_name);
    let result = write_export(db, &tmp).and_then(|()| Ok(std::fs::rename(&tmp, target)?));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn write_export(db: &Db, tmp: &Path) -> Result<()> {
    let snap = db.snapshot()?;
    let (tasks, threads): (Vec<_>, Vec<_>) = snap.threads.iter().partition(|t| t.stage.is_some());
    let mut w = BufWriter::new(File::create(tmp)?);
    write!(w, "{{\"version\":{EXPORT_VERSION},\"projects\":")?;
    serde_json::to_writer(&mut w, &snap.projects)?;
    w.write_all(b",\"threads\":")?;
    serde_json::to_writer(&mut w, &threads)?;
    w.write_all(b",\"tasks\":")?;
    serde_json::to_writer(&mut w, &tasks)?;
    w.write_all(b",\"settings\":")?;
    serde_json::to_writer(&mut w, &snap.settings)?;
    w.write_all(b",\"board\":")?;
    serde_json::to_writer(&mut w, &snap.board)?;
    w.write_all(b",\"projectBoards\":")?;
    serde_json::to_writer(&mut w, &snap.project_boards)?;
    w.write_all(b",\"accounts\":")?;
    // The e-mail of a login is private and the file is made to be shared (a bug report, a
    // backup in a cloud folder): the nickname, plan and color say enough about an account.
    let accounts: Vec<_> = snap
        .accounts
        .iter()
        .cloned()
        .map(|a| Account { email: None, ..a })
        .collect();
    serde_json::to_writer(&mut w, &accounts)?;
    // Items can be many and large: one at a time.
    w.write_all(b",\"items\":[")?;
    let mut stmt = db.conn.prepare(&format!(
        "SELECT {ITEM_COLUMNS} FROM items ORDER BY thread_id, seq"
    ))?;
    let mut rows = stmt.query([])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        if let Some(item) = item_from_row(row)? {
            if !std::mem::take(&mut first) {
                w.write_all(b",")?;
            }
            serde_json::to_writer(&mut w, &item)?;
        }
    }
    w.write_all(b"]}")?;
    w.flush()?;
    w.get_ref().sync_all()?;
    Ok(())
}

/// Database, raw logs and the folders Apex made for accounts. Never a default
/// folder (`remove_managed_dir` checks) and never a repository. Leaves a new empty
/// database, so the store stays usable. Returns the accounts, whose keys the caller wipes.
pub(super) fn delete_all(db: &mut Db) -> Result<Vec<AccountId>> {
    let accounts = db.accounts()?;
    for a in &accounts {
        remove_managed_dir(&db.dir, &a.config_dir)?;
    }
    match std::fs::remove_dir_all(logs_dir(&db.dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    db.reset()?;
    Ok(accounts.into_iter().map(|a| a.account.id).collect())
}
