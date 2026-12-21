//! The only place with OS-specific code.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::OnceCell;

use crate::error::{Error, Result};

mod process;
#[cfg(unix)]
#[path = "unix.rs"]
mod sys;
#[cfg(not(unix))]
#[path = "windows.rs"]
mod sys;
#[cfg(test)]
mod tests;

pub use process::ProcessTree;

enum Signal {
    Hup,
    Term,
    Kill,
}

const SHELL_TIMEOUT: Duration = Duration::from_secs(5);
const START: &str = "__APEX_PATH_START__";
const END: &str = "__APEX_PATH_END__";
// printf and a quoted $PATH behave the same in bash, zsh and fish. Markers hide
// whatever the user's profile prints.
const SHELL_SCRIPT: &str = r#"printf '__APEX_PATH_START__%s__APEX_PATH_END__' "$PATH""#;

/// Resolves when the OS asks the process to stop (SIGINT or SIGTERM; Ctrl+C on Windows).
pub async fn termination_signal() {
    sys::termination_signal().await;
}

/// The user's `$SHELL`, or the system's default shell.
pub fn default_shell() -> PathBuf {
    sys::default_shell()
}

/// SIGHUP (or SIGKILL when `kill`) to a whole process group, such as a terminal's
/// shell and its jobs. A gone group is fine; ids that are not a real group are ignored.
pub fn signal_process_group(pgid: i32, kill: bool) {
    // 0 and 1 would reach our own group or everything.
    if let Ok(pgid) = u32::try_from(pgid)
        && pgid > 1
    {
        let signal = if kill { Signal::Kill } else { Signal::Hup };
        sys::signal_group(pgid, signal);
    }
}

/// The process groups that have a process in the session led by `session`: the shell
/// of a terminal, the group in front, and the jobs it started with `&`. Empty where
/// the OS cannot list processes this way.
pub fn session_groups(session: i32) -> Vec<i32> {
    sys::session_groups(session)
}

/// `~/.apex`, or `APEX_HOME` when set (tests and the CLI). Not created here.
pub fn data_dir() -> Result<PathBuf> {
    data_dir_from(std::env::var_os("APEX_HOME"), std::env::home_dir())
}

fn data_dir_from(over: Option<OsString>, home: Option<PathBuf>) -> Result<PathBuf> {
    match over.filter(|p| !p.is_empty()) {
        Some(dir) => Ok(dir.into()),
        None => home
            .map(|h| h.join(".apex"))
            .ok_or(Error::NotFound("home directory")),
    }
}

/// PATH for child processes: the login shell's PATH, then ours, then the usual
/// tool dirs. Resolved once. An app opened from the menu has no terminal PATH,
/// and agents need it as much as we do to find node, git and so on.
pub async fn child_path() -> &'static OsStr {
    static PATH: OnceCell<OsString> = OnceCell::const_new();
    PATH.get_or_init(|| async {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        let from_shell = shell_path(Path::new(&shell), SHELL_TIMEOUT)
            .await
            .inspect_err(|e| tracing::warn!(error = %e, "login shell PATH unavailable"))
            .ok();
        let current = std::env::var_os("PATH");
        let extra = sys::usual_dirs(std::env::home_dir().as_deref());
        merge(from_shell, current.clone(), extra).unwrap_or_else(|_| current.unwrap_or_default())
    })
    .await
    .as_os_str()
}

/// Finds `claude`, `codex`, `git`... A path typed by the user wins, and must be valid.
pub async fn find_program(name: &str, override_path: Option<&Path>) -> Result<PathBuf> {
    let not_found = || Error::ProgramNotFound(name.to_owned());
    let (name_owned, over) = (name.to_owned(), override_path.map(Path::to_owned));
    let path = match over {
        Some(_) => OsString::new(),
        None => child_path().await.to_owned(),
    };
    tokio::task::spawn_blocking(move || match over {
        Some(p) => sys::is_executable(&p).then_some(p),
        None => search(&name_owned, &path),
    })
    .await
    .map_err(|e| Error::Invalid(e.to_string()))?
    .ok_or_else(not_found)
}

fn search(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|p| sys::is_executable(p))
}

fn merge(
    shell: Option<OsString>,
    current: Option<OsString>,
    extra: Vec<PathBuf>,
) -> Result<OsString> {
    let mut seen = HashSet::new();
    let dirs: Vec<PathBuf> = shell
        .iter()
        .chain(current.iter())
        .flat_map(std::env::split_paths)
        .chain(extra)
        .filter(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()))
        .collect();
    std::env::join_paths(dirs).map_err(|e| Error::Invalid(e.to_string()))
}

/// Asks the user's login shell for its PATH.
async fn shell_path(shell: &Path, timeout: Duration) -> Result<OsString> {
    let mut cmd = Command::new(shell);
    cmd.args(["-lic", SHELL_SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut tree = ProcessTree::spawn(&mut cmd)?;
    let mut stdout = tree
        .child
        .stdout
        .take()
        .ok_or(Error::Invalid("no stdout".into()))?;
    let read = async {
        let mut buf = Vec::new();
        loop {
            let n = stdout.read_buf(&mut buf).await?;
            if n == 0 || String::from_utf8_lossy(&buf).contains(END) {
                return Ok::<_, std::io::Error>(buf);
            }
        }
    };
    // Dropping `tree` kills the shell and anything its profile started.
    let buf = tokio::time::timeout(timeout, read)
        .await
        .map_err(|_| Error::Invalid("login shell timed out".into()))??;
    let text = String::from_utf8_lossy(&buf);
    text.split_once(START)
        .and_then(|(_, rest)| rest.split_once(END))
        .map(|(path, _)| path)
        .filter(|p| !p.is_empty())
        .map(OsString::from)
        .ok_or(Error::Invalid("login shell printed no PATH".into()))
}

/// True when the kernel refuses unprivileged user namespaces to confined programs
/// (Ubuntu's `apparmor_restrict_unprivileged_userns`), which breaks the provider sandboxes
/// unless they are given extra room. False where the setting does not exist.
pub fn restricts_user_namespaces() -> bool {
    sys::restricts_user_namespaces()
}

const ACCOUNT_VARS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CLAUDECODE",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
];
const ACCOUNT_PREFIXES: [&str; 3] = ["CLAUDE_CODE_", "ANTHROPIC_", "OPENAI_"];

/// Removes every variable that could pick an account for the child, so the
/// account the user chose always wins. Call before setting the chosen account's own.
pub fn clean_env(cmd: &mut Command) {
    remove_account_vars(cmd, std::env::vars_os().map(|(k, _)| k));
}

fn remove_account_vars(cmd: &mut Command, names: impl Iterator<Item = OsString>) {
    for name in names {
        let hit = name.to_str().is_some_and(|n| {
            ACCOUNT_VARS.contains(&n) || ACCOUNT_PREFIXES.iter().any(|p| n.starts_with(p))
        });
        if hit {
            cmd.env_remove(name);
        }
    }
}
