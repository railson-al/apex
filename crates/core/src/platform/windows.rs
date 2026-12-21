//! Windows is not supported yet: everything fails with a clear error.

use std::path::{Path, PathBuf};

use tokio::process::{Child, Command};

use super::Signal;
use crate::error::{Error, Result};

pub fn spawn(_cmd: &mut Command) -> Result<Child> {
    Err(Error::Unsupported("windows"))
}

pub fn signal_group(_pgid: u32, _signal: Signal) {}

pub fn is_executable(_path: &Path) -> bool {
    false
}

pub fn usual_dirs(_home: Option<&Path>) -> Vec<PathBuf> {
    Vec::new()
}

pub fn restricts_user_namespaces() -> bool {
    false
}

pub fn default_shell() -> PathBuf {
    PathBuf::from("powershell.exe")
}

pub fn session_groups(_session: i32) -> Vec<i32> {
    Vec::new()
}

/// Resolves on Ctrl+C, the only stop request Windows delivers to a console process.
pub async fn termination_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
