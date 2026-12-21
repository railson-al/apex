//! One thin Tauri command per engine method, same name, same argument names (the UI sends
//! them in camelCase and Tauri maps them to these snake_case parameters). Errors go to the
//! UI as plain strings, which is what `reportError` shows.

use std::path::PathBuf;

use apex_core::accounts::Secret;
use apex_core::engine::Engine;
use apex_core::model::*;
use serde::{Deserialize, Deserializer};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::shell::Shell;

macro_rules! engine_commands {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)+) => {$(
        #[tauri::command]
        pub async fn $name(engine: State<'_, Engine>, $($arg: $ty),*) -> Result<$ret, String> {
            engine.$name($($arg),*).await.map_err(|e| e.to_string())
        }
    )+};
}

engine_commands! {
    snapshot() -> Snapshot;
    thread_items(thread_id: ThreadId, before_seq: Option<i64>, limit: u32) -> Vec<Item>;
    add_project(path: PathBuf) -> Project;
    trust_project(id: ProjectId) -> ();
    remove_project(id: ProjectId) -> ();
    set_allowed_accounts(id: ProjectId, accounts: Option<Vec<AccountId>>) -> ();
    login_account(id: AccountId) -> ();
    cancel_login(id: AccountId) -> ();
    set_account_slots(id: AccountId, slots: u8) -> ();
    update_account(id: AccountId, name: String, color: Option<AccountColor>) -> ();
    disconnect_account(id: AccountId) -> ();
    list_branches(project_id: ProjectId) -> Branches;
    create_thread(thread: NewThread) -> Thread;
    send_message(thread_id: ThreadId, text: String) -> ();
    stop_thread(id: ThreadId) -> ();
    delete_thread(id: ThreadId) -> ();
    set_thread_selection(id: ThreadId, selection: Selection) -> ();
    set_thread_permission(id: ThreadId, permission: Permission) -> ();
    answer_permission(thread_id: ThreadId, request_id: RequestId, decision: PermissionDecision) -> ();
    create_task(task: NewTask) -> Thread;
    move_task(id: ThreadId, stage: Stage, position: Option<f64>) -> ();
    approve_plan(id: ThreadId) -> ();
    approve_review(id: ThreadId) -> ();
    request_plan_change(id: ThreadId, text: String) -> ();
    return_task(id: ThreadId, text: Option<String>) -> ();
    merge_pr(id: ThreadId) -> ();
    resume_thread(id: ThreadId) -> ();
    open_thread(id: Option<ThreadId>) -> ();
    git_status(id: ThreadId) -> GitStatus;
    file_diff(id: ThreadId, path: String) -> FileDiff;
    commit(id: ThreadId, message: String) -> ();
    list_dir(id: ThreadId, path: String) -> Vec<DirEntry>;
    pr_refresh(id: ThreadId) -> Option<PullRequest>;
    pr_file_diff(id: ThreadId, path: String) -> FileDiff;
    terminal_open(thread_id: ThreadId, cols: u16, rows: u16) -> TerminalId;
    terminal_write(id: TerminalId, data: String) -> ();
    terminal_resize(id: TerminalId, cols: u16, rows: u16) -> ();
    terminal_close(id: TerminalId) -> ();
    update_settings(settings: Settings) -> ();
    update_board(project_id: Option<ProjectId>, board: Option<BoardConfig>) -> ();
    data_usage() -> DataUsage;
    clean_worktrees() -> ();
    export_data(path: PathBuf) -> ();
    delete_all_data() -> ();
    account_usage(id: AccountId) -> AccountUsage;
    refresh_models(provider: Option<Provider>) -> ();
    update_program(provider: Provider) -> ProgramUpdate;
}

/// An API key as it arrives from the UI. It becomes a `Secret` while it is deserialised, so
/// it is never in a type that can be printed, and this type has no `Debug` on purpose.
pub struct Key(Secret);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(|key| Self(Secret::new(key)))
    }
}

#[tauri::command]
pub async fn connect_account(
    engine: State<'_, Engine>,
    provider: Provider,
    kind: AccountKind,
    name: String,
    key: Option<Key>,
) -> Result<Account, String> {
    engine
        .connect_account(provider, kind, name, key.map(|k| k.0))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_account_key(
    engine: State<'_, Engine>,
    id: AccountId,
    key: Key,
) -> Result<(), String> {
    engine
        .set_account_key(id, key.0)
        .await
        .map_err(|e| e.to_string())
}

/// Opens `<data dir>/logs` in the file manager. The window may not open paths itself.
#[tauri::command]
pub async fn open_logs_dir(app: AppHandle, shell: State<'_, Shell>) -> Result<(), String> {
    let dir = shell.logs_dir();
    let created = dir.clone();
    tauri::async_runtime::spawn_blocking(move || std::fs::create_dir_all(created))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}
