#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! One login at a time per account.
//!
//! The `claude` of these tests is a wrapper that counts its `auth login` runs and, for each,
//! stops on a FIFO until the test lets it go. It ignores SIGTERM, so a cancelled login takes
//! the two seconds of grace to die: a window in which "being cancelled" is observable.

mod engine_support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use apex_core::error::Error;
use apex_core::model::*;
use engine_support::*;
use tempfile::TempDir;

const WRAPPER: &str = r#"#!/bin/sh
D="$(dirname "$0")"
if [ "$1 $2" = "auth login" ]; then
  echo x >> "$D/logins"
  trap '' TERM
  echo started > "$D/started"
  cat "$D/release" > /dev/null
fi
exec "$(cat "$D/real")" "$@"
"#;

struct Wrapper {
    dir: TempDir,
    claude: PathBuf,
}

fn unblock(path: &Path) {
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path);
}

impl Wrapper {
    fn install(real: &Path) -> Self {
        let dir = TempDir::new().unwrap();
        let claude = dir.path().join("claude");
        std::fs::write(&claude, WRAPPER).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("real"), real.to_str().unwrap()).unwrap();
        for name in ["started", "release"] {
            let status = std::process::Command::new("mkfifo")
                .arg(dir.path().join(name))
                .status()
                .unwrap();
            assert!(status.success());
        }
        Self { dir, claude }
    }

    /// Returns when a login process is waiting.
    async fn started(&self) {
        let path = self.dir.path().join("started");
        tokio::task::spawn_blocking(move || std::fs::read_to_string(path).unwrap())
            .await
            .unwrap();
    }

    /// Lets the waiting login process go on (to the fake program, which logs in).
    async fn release(&self) {
        let path = self.dir.path().join("release");
        tokio::task::spawn_blocking(move || {
            drop(std::fs::OpenOptions::new().write(true).open(path).unwrap());
        })
        .await
        .unwrap();
    }

    fn logins(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("logins"))
            .unwrap_or_default()
            .lines()
            .count()
    }
}

impl Drop for Wrapper {
    fn drop(&mut self) {
        unblock(&self.dir.path().join("started"));
        unblock(&self.dir.path().join("release"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_login_of_the_same_account_is_one_process_and_cancel_still_works() {
    let mut h = Harness::new().await;
    let wrapper = Wrapper::install(&h.bins.claude);
    let mut settings = settings_with(&h.bins);
    settings
        .program_paths
        .insert("claude".into(), wrapper.claude.clone());
    h.engine.update_settings(settings).await.unwrap();

    let account = h
        .engine
        .connect_account(
            Provider::Claude,
            AccountKind::Subscription,
            "A".into(),
            None,
        )
        .await
        .unwrap();
    wrapper.started().await;
    // A double click is not an error, and it starts nothing.
    h.engine.login_account(account.id.clone()).await.unwrap();
    h.engine.login_account(account.id.clone()).await.unwrap();
    // The cancel reaches the login that runs.
    h.engine.cancel_login(account.id.clone()).await.unwrap();
    // While it dies, a new login is refused with a reason.
    match h.engine.login_account(account.id.clone()).await {
        Err(Error::Invalid(message)) => assert!(message.contains("cancel"), "{message}"),
        other => panic!("expected Error::Invalid while cancelling, got {other:?}"),
    }
    // Never connected: the account goes with its login.
    let id = account.id.clone();
    h.until(|s| s.accounts.iter().all(|a| a.id != id).then_some(()))
        .await;
    assert_eq!(wrapper.logins(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_after_the_first_one_ended_starts_again() {
    let mut h = Harness::new().await;
    let wrapper = Wrapper::install(&h.bins.claude);
    let mut settings = settings_with(&h.bins);
    settings
        .program_paths
        .insert("claude".into(), wrapper.claude.clone());
    h.engine.update_settings(settings).await.unwrap();

    let account = h
        .engine
        .connect_account(
            Provider::Claude,
            AccountKind::Subscription,
            "A".into(),
            None,
        )
        .await
        .unwrap();
    wrapper.started().await;
    wrapper.release().await;
    let id = account.id.clone();
    h.until(|s| {
        s.accounts
            .iter()
            .find(|a| a.id == id && a.state == AccountState::Ready)
            .map(|_| ())
    })
    .await;
    // The first login is over: the next one is a new process.
    h.engine.login_account(account.id.clone()).await.unwrap();
    wrapper.started().await;
    assert_eq!(wrapper.logins(), 2);
    wrapper.release().await;
}
