//! Linux and macOS.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::process::{Pid, Signal as RustixSignal, kill_process_group};
use tokio::process::{Child, Command};

use super::Signal;
use crate::error::Result;

/// Own process group, so one signal reaches the whole tree.
pub fn spawn(cmd: &mut Command) -> Result<Child> {
    Ok(cmd.process_group(0).kill_on_drop(true).spawn()?)
}

pub fn signal_group(pgid: u32, signal: Signal) {
    let Some(pid) = i32::try_from(pgid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let signal = match signal {
        Signal::Hup => RustixSignal::HUP,
        Signal::Term => RustixSignal::TERM,
        Signal::Kill => RustixSignal::KILL,
    };
    // ESRCH means the group is already gone, which is the goal.
    if let Err(e) = kill_process_group(pid, signal)
        && e != rustix::io::Errno::SRCH
    {
        tracing::warn!(error = %e, pgid, "could not signal process group");
    }
}

pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where user tools usually live, for apps started without the terminal PATH.
pub fn usual_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = home
        .into_iter()
        .flat_map(|h| [h.join(".local/bin"), h.join(".cargo/bin"), h.join("bin")])
        .collect();
    dirs.extend(
        [
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/usr/bin",
            "/bin",
            "/snap/bin",
        ]
        .map(PathBuf::from),
    );
    dirs
}

pub fn restricts_user_namespaces() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
        .is_ok_and(|v| v.trim() == "1")
}

pub fn default_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .map_or_else(|| PathBuf::from("/bin/sh"), PathBuf::from)
}

/// Linux lists processes in `/proc`. Elsewhere there is no cheap way, so the
/// caller falls back to the groups it already knows.
#[cfg(target_os = "linux")]
pub fn session_groups(session: i32) -> Vec<i32> {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for entry in procs.flatten() {
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // "pid (name) state ppid pgrp session ...": the name may hold spaces and parens.
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let mut fields = rest.split_whitespace().skip(2);
        if let (Some(group), Some(sid)) = (fields.next(), fields.next())
            && sid.parse() == Ok(session)
            && let Ok(group) = group.parse()
        {
            groups.push(group);
        }
    }
    groups.sort_unstable();
    groups.dedup();
    groups
}

#[cfg(not(target_os = "linux"))]
pub fn session_groups(_session: i32) -> Vec<i32> {
    Vec::new()
}

/// Resolves on SIGINT or SIGTERM. If SIGTERM cannot be hooked, only Ctrl+C counts.
pub async fn termination_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "cannot listen for SIGTERM");
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
