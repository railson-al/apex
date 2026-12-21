#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What the user asks of the programs on demand: usage of a subscription, models and the
//! official updater. The fake agent answers; files beside it (`<program>.update-mode`,
//! `<program>.version`) and in the account's folder (`fake-usage`) steer it.

mod engine_support;

use std::path::PathBuf;
use std::time::Duration;

use apex_core::accounts::Secret;
use apex_core::error::Error;
use apex_core::model::*;
use engine_support::*;

/// The folder of the only account a test has.
fn account_dir(h: &Harness) -> PathBuf {
    let mut dirs: Vec<_> = std::fs::read_dir(h.data.path().join("accounts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 1, "the test has one account");
    dirs.remove(0)
}

fn steer_usage(h: &Harness, mode: &str) {
    std::fs::write(account_dir(h).join("fake-usage"), mode).unwrap();
}

fn steer(h: &Harness, program: &str, file: &str, content: &str) {
    std::fs::write(h.bins.dir.path().join(format!("{program}.{file}")), content).unwrap();
}

fn kinds(usage: &AccountUsage) -> Vec<UsageKind> {
    usage.windows.iter().map(|w| w.kind.clone()).collect()
}

// ------------------------------------------------------------------------- usage

#[tokio::test(flavor = "multi_thread")]
async fn claude_usage_has_the_windows_of_the_program_and_leaves_the_account_alone() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let before = now();
    let usage = h.engine.account_usage(account.id.clone()).await.unwrap();
    assert!(usage.read_at >= before);
    assert_eq!(
        kinds(&usage),
        [
            UsageKind::FiveHours,
            UsageKind::Week,
            UsageKind::WeekOfModel {
                name: "Fable".into()
            }
        ]
    );
    assert!((usage.windows[1].used_percent - 20.0).abs() < f64::EPSILON);
    assert_eq!(usage.windows[0].resets_at, Some(1_797_885_600_000));
    assert_eq!(h.account_of(&account.id).await.state, AccountState::Ready);
}

fn now() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap())
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_usage_has_the_two_windows_with_their_reset_times() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Codex, "Main").await;
    let usage = h.engine.account_usage(account.id.clone()).await.unwrap();
    assert_eq!(kinds(&usage), [UsageKind::FiveHours, UsageKind::Week]);
    assert!((usage.windows[0].used_percent - 4.0).abs() < f64::EPSILON);
    assert_eq!(usage.windows[0].resets_at, Some(1_797_786_012_000));
    assert!((usage.windows[1].used_percent - 1.0).abs() < f64::EPSILON);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_does_not_say_gives_no_windows() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    for mode in ["error", "none"] {
        steer_usage(&h, mode);
        let usage = h.engine.account_usage(account.id.clone()).await.unwrap();
        assert!(usage.windows.is_empty(), "{mode}");
    }
    let mut h = Harness::new().await;
    let account = h.account(Provider::Codex, "Main").await;
    for mode in ["old", "none"] {
        steer_usage(&h, mode);
        let usage = h.engine.account_usage(account.id.clone()).await.unwrap();
        assert!(usage.windows.is_empty(), "{mode}");
    }
    // Any other refusal of Codex is an error, not silence.
    steer_usage(&h, "error");
    let err = h
        .engine
        .account_usage(account.id.clone())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Agent(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn usage_is_refused_for_a_key_an_account_not_logged_in_and_an_unknown_one() {
    let h = Harness::new().await;
    let key = h
        .engine
        .connect_account(
            Provider::Claude,
            AccountKind::ApiKey,
            "Key".into(),
            Some(Secret::new("sk-test-not-real")),
        )
        .await
        .unwrap();
    let err = h.engine.account_usage(key.id).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err:?}");
    let out = h
        .engine
        .connect_account(
            Provider::Codex,
            AccountKind::Subscription,
            "Out".into(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(out.state, AccountState::Disconnected);
    let err = h.engine.account_usage(out.id).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err:?}");
    let err = h
        .engine
        .account_usage(AccountId("nobody".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotFound("account")), "{err:?}");
}

// ----------------------------------------------------------------------- updating

fn failed_line(err: Error) -> String {
    match err {
        Error::UpdateFailed(line) => line,
        other => panic!("not an update failure: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_with_nothing_new_keeps_the_version() {
    let h = Harness::new().await;
    let done = h.engine.update_program(Provider::Claude).await.unwrap();
    assert_eq!(done.before.as_deref(), Some("0.0.0-fake (Claude Code)"));
    assert_eq!(done.after, done.before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_reports_both_versions_and_the_snapshot_follows() {
    let mut h = Harness::new().await;
    steer(&h, "codex", "update-mode", "upgrade");
    steer(&h, "codex", "update-to", "codex-cli 9.9.9");
    let done = h.engine.update_program(Provider::Codex).await.unwrap();
    assert_eq!(done.before.as_deref(), Some("codex-cli 0.0.0-fake"));
    assert_eq!(done.after.as_deref(), Some("codex-cli 9.9.9"));
    let version = h
        .until(|s| {
            s.programs
                .iter()
                .find(|p| p.name == "codex")
                .and_then(|p| p.version.clone())
                .filter(|v| v.contains("9.9.9"))
        })
        .await;
    assert_eq!(version, "codex-cli 9.9.9");
    // The other provider was not touched.
    let claude = h.engine.snapshot().await.unwrap().programs;
    assert_eq!(
        claude
            .iter()
            .find(|p| p.name == "claude")
            .and_then(|p| p.version.as_deref()),
        Some("0.0.0-fake (Claude Code)")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_ends_with_the_accounts_of_the_provider_ready_and_with_their_models() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let stored = account.models.len();
    assert!(stored > 0);
    h.engine.update_program(Provider::Claude).await.unwrap();
    let again = h.account_of(&account.id).await;
    assert_eq!(again.models.len(), stored);
    assert_eq!(again.state, AccountState::Ready);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_updater_returns_its_last_line_without_credentials() {
    let h = Harness::new().await;
    steer(&h, "claude", "update-mode", "fail");
    let line = failed_line(h.engine.update_program(Provider::Claude).await.unwrap_err());
    assert_eq!(
        line,
        "error: could not reach https://updates.example.invalid/latest"
    );
    // The failure releases the provider: the next try runs.
    steer(&h, "claude", "update-mode", "current");
    h.engine.update_program(Provider::Claude).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_output_is_bounded_and_colors_are_gone() {
    let h = Harness::new().await;
    steer(&h, "codex", "update-mode", "noisy");
    let line = failed_line(h.engine.update_program(Provider::Codex).await.unwrap_err());
    assert_eq!(line, "error: disk is full");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_updater_that_never_ends_is_killed_with_everything_it_started() {
    let h = Harness::with(|o| o.update_timeout = Duration::from_millis(600)).await;
    let fifo = Fifo::new();
    steer(
        &h,
        "claude",
        "update-mode",
        &format!("hang:{}", fifo.path.display()),
    );
    let reader = fifo.reader();
    let line = failed_line(h.engine.update_program(Provider::Claude).await.unwrap_err());
    assert!(line.contains("did not finish"), "{line}");
    closed(reader).await;
    steer(&h, "claude", "update-mode", "current");
    h.engine.update_program(Provider::Claude).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_is_not_installed_is_a_typed_error() {
    let h = Harness::new().await;
    let mut settings = settings_with(&h.bins);
    settings
        .program_paths
        .insert("claude".into(), PathBuf::from("/nonexistent/claude"));
    h.engine.update_settings(settings).await.unwrap();
    let err = h.engine.update_program(Provider::Claude).await.unwrap_err();
    assert!(matches!(err, Error::ProgramNotFound(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_update_while_an_agent_of_the_provider_works() {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let thread = h
        .new_thread(&project, &claude, "sonnet", "[[say:working]][[hang]]")
        .await;
    h.until_items(&thread.id, |i| has_agent_text(i, "working").then_some(()))
        .await;
    let err = h.engine.update_program(Provider::Claude).await.unwrap_err();
    assert!(matches!(err, Error::AgentsRunning), "{err:?}");
    // The other provider has no agent: it can update.
    h.engine.update_program(Provider::Codex).await.unwrap();
    h.engine.stop_thread(thread.id.clone()).await.unwrap();
    h.until_note(&thread.id, Note::StoppedByUser).await;
    h.until(|s| {
        s.accounts
            .iter()
            .find(|a| a.id == claude.id && a.in_use == 0)
            .map(|_| ())
    })
    .await;
    h.engine.update_program(Provider::Claude).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_update_per_provider_and_no_agent_starts_in_the_middle_of_it() {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let started = Fifo::new();
    let release = Fifo::new();
    steer(
        &h,
        "claude",
        "update-mode",
        &format!("gate:{}:{}", started.path.display(), release.path.display()),
    );
    let waiting_for_start = started.reader();
    let engine = h.engine.clone();
    let update = tokio::spawn(async move { engine.update_program(Provider::Claude).await });
    // The updater is running now.
    closed(waiting_for_start).await;
    let err = h.engine.update_program(Provider::Claude).await.unwrap_err();
    assert!(matches!(err, Error::UpdateRunning), "{err:?}");
    // An agent asked for now waits for its slot instead of starting.
    let thread = h
        .new_thread(&project, &claude, "sonnet", "[[say:started late]]")
        .await;
    h.until_note(&thread.id, Note::InQueue { position: 1 })
        .await;
    assert_eq!(h.account_of(&claude.id).await.in_use, 0);
    assert!(!has_agent_text(&h.items(&thread.id).await, "started late"));
    // Let the updater finish: the waiting agent goes on.
    let path = release.path.clone();
    tokio::task::spawn_blocking(move || std::fs::write(path, "").unwrap())
        .await
        .unwrap();
    let done = update.await.unwrap().unwrap();
    assert_eq!(done.before, done.after);
    h.until_items(&thread.id, |i| {
        has_agent_text(i, "started late").then_some(())
    })
    .await;
}

// -------------------------------------------------------------------------- models

#[tokio::test(flavor = "multi_thread")]
async fn refreshing_models_asks_every_logged_in_account_and_ends() {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "A").await;
    let codex = h.account(Provider::Codex, "B").await;
    h.engine.refresh_models(None).await.unwrap();
    h.engine
        .refresh_models(Some(Provider::Codex))
        .await
        .unwrap();
    assert_eq!(
        h.account_of(&claude.id).await.models.len(),
        claude.models.len()
    );
    assert_eq!(
        h.account_of(&codex.id).await.models.len(),
        codex.models.len()
    );
    h.engine.shutdown().await;
    let err = h.engine.refresh_models(None).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err:?}");
}
