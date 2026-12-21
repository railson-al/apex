use std::process::ExitStatus;
use std::time::Duration;

use tokio::process::{Child, Command};

use super::{Signal, sys};
use crate::error::{Error, Result};

/// A child that leads its own process group. Whatever it starts stays in the
/// group, so killing the group kills the whole tree. Dropping it kills the group.
#[derive(Debug)]
pub struct ProcessTree {
    /// Take the pipes from here. Wait with `wait` or `kill_tree`, not `child.wait`,
    /// so grandchildren do not outlive it.
    pub child: Child,
    pgid: Option<u32>,
}

impl ProcessTree {
    /// The caller sets arguments, cwd, env and stdio. See `clean_env` for accounts.
    pub fn spawn(cmd: &mut Command) -> Result<Self> {
        let child = sys::spawn(cmd)?;
        let pgid = child
            .id()
            .ok_or(Error::Invalid("child exited at spawn".into()))?;
        Ok(Self {
            child,
            pgid: Some(pgid),
        })
    }

    /// Waits for the child, then kills what it left running in the group.
    pub async fn wait(&mut self) -> Result<ExitStatus> {
        let status = self.child.wait().await?;
        self.kill_group();
        Ok(status)
    }

    /// SIGTERM to the group, up to `grace` for the child to exit, then SIGKILL to the group.
    pub async fn kill_tree(&mut self, grace: Duration) -> Result<ExitStatus> {
        if let Some(pgid) = self.pgid {
            sys::signal_group(pgid, Signal::Term);
        }
        let exited = tokio::time::timeout(grace, self.child.wait()).await.ok();
        self.kill_group();
        match exited {
            Some(status) => Ok(status?),
            None => Ok(self.child.wait().await?),
        }
    }

    fn kill_group(&mut self) {
        if let Some(pgid) = self.pgid.take() {
            sys::signal_group(pgid, Signal::Kill);
        }
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        self.kill_group();
    }
}
