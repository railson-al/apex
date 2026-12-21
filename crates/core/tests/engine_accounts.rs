#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Who an account is (e-mail, plan, nickname, color) and how a new login is explained.
//!
//! The `claude` of the login tests is a wrapper around the fake agent. Files beside it pick
//! what it does: `status.json` is the answer of `auth status`, `login-mode` is `refuse`
//! (prints the link, ends without logging in) or `hang` (prints the link and waits).

mod engine_support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use apex_core::error::Error;
use apex_core::model::*;
use engine_support::*;
use tempfile::TempDir;
use tokio::sync::broadcast;

const WRAPPER: &str = r#"#!/bin/sh
D="$(dirname "$0")"
if [ "$1 $2" = "auth status" ] && [ -f "$D/status.json" ]; then cat "$D/status.json"; exit 0; fi
if [ "$1 $2" = "auth login" ] && [ -f "$D/login-mode" ]; then
  echo "Open this URL to sign in: https://example.invalid/code?once=1"
  case "$(cat "$D/login-mode")" in
    refuse) exit 1 ;;
    hang) exec sleep 1000 ;;
  esac
fi
exec "$(cat "$D/real")" "$@"
"#;

struct Wrapper {
    dir: TempDir,
    claude: PathBuf,
}

impl Wrapper {
    fn install(real: &std::path::Path) -> Self {
        let dir = TempDir::new().unwrap();
        let claude = dir.path().join("claude");
        std::fs::write(&claude, WRAPPER).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("real"), real.to_str().unwrap()).unwrap();
        Self { dir, claude }
    }

    fn set(&self, file: &str, content: &str) {
        std::fs::write(self.dir.path().join(file), content).unwrap();
    }
}

async fn use_wrapper(h: &mut Harness) -> Wrapper {
    let wrapper = Wrapper::install(&h.bins.claude);
    let mut settings = settings_with(&h.bins);
    settings
        .program_paths
        .insert("claude".into(), wrapper.claude.clone());
    h.engine.update_settings(settings).await.unwrap();
    wrapper
}

/// The next event `pick` accepts. A lagging receiver is not an error here.
async fn next<T>(
    rx: &mut broadcast::Receiver<Event>,
    mut pick: impl FnMut(&Event) -> Option<T>,
) -> T {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Some(found) = pick(&event) {
                        return found;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("engine closed"),
            }
        }
    };
    tokio::time::timeout(WAIT, wait)
        .await
        .expect("timed out waiting for an event")
}

async fn connect(h: &Harness, provider: Provider, name: &str) -> Account {
    h.engine
        .connect_account(provider, AccountKind::Subscription, name.into(), None)
        .await
        .unwrap()
}

fn failure_of(id: &AccountId) -> impl FnMut(&Event) -> Option<(Provider, String, LoginFailure)> {
    let id = id.clone();
    move |e| match e {
        Event::LoginFailed {
            account_id,
            provider,
            name,
            reason,
        } if *account_id == id => Some((*provider, name.clone(), *reason)),
        _ => None,
    }
}

// ----------------------------------------------------------------- identity

#[tokio::test(flavor = "multi_thread")]
async fn a_login_stores_the_email_and_plan_the_program_reports() {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "Work").await;
    let codex = h.account(Provider::Codex, "Home").await;
    let claude = h.account_of(&claude.id).await;
    let codex = h.account_of(&codex.id).await;
    assert_eq!(claude.email.as_deref(), Some("fake.user@example.com"));
    assert_eq!(claude.plan.as_deref(), Some("pro"));
    assert_eq!(codex.email.as_deref(), Some("fake.user@example.com"));
    assert_eq!(codex.plan.as_deref(), Some("plus"));
    // Saved: a new engine on the same folder has them before it asks anything.
    h.engine.shutdown().await;
    h.reopen(|_| {}).await;
    let again = h.account_of(&claude.id).await;
    assert_eq!(again.email, claude.email);
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_that_changes_is_stored_again_and_blank_is_nothing() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    wrapper.set(
        "status.json",
        r#"{"loggedIn":true,"email":"one@example.com","subscriptionType":"pro"}"#,
    );
    let account = h.account(Provider::Claude, "A").await;
    let id = account.id.clone();
    let a = h.account_of(&id).await;
    assert_eq!(a.email.as_deref(), Some("one@example.com"));
    assert_eq!(a.plan.as_deref(), Some("pro"));

    // The user signs in with another subscription: the next probe sees it.
    wrapper.set(
        "status.json",
        r#"{"loggedIn":true,"email":"two@example.com","subscriptionType":"max"}"#,
    );
    h.engine.login_account(id.clone()).await.unwrap();
    h.until(|s| {
        s.accounts
            .iter()
            .find(|a| a.id == id && a.email.as_deref() == Some("two@example.com"))
            .map(|_| ())
    })
    .await;
    assert_eq!(h.account_of(&id).await.plan.as_deref(), Some("max"));

    // A program that says nothing about it clears it; odd types and blanks are nothing too.
    wrapper.set(
        "status.json",
        r#"{"loggedIn":true,"email":"  ","subscriptionType":7}"#,
    );
    h.engine.login_account(id.clone()).await.unwrap();
    h.until(|s| {
        s.accounts
            .iter()
            .find(|a| a.id == id && a.email.is_none() && a.plan.is_none())
            .map(|_| ())
    })
    .await;
    // The models stayed.
    assert!(!h.account_of(&id).await.models.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_the_program_gives_no_identity_shows_none() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    // What `claude auth status` says for an API key: logged in, nobody to name.
    wrapper.set("status.json", r#"{"loggedIn":true,"authMethod":"api_key"}"#);
    let account = h
        .engine
        .connect_account(
            Provider::Claude,
            AccountKind::ApiKey,
            "Key".into(),
            Some(apex_core::accounts::Secret::new(
                "sk-ant-TESTKEY-0123456789",
            )),
        )
        .await
        .unwrap();
    let id = account.id.clone();
    h.until(|s| {
        s.accounts
            .iter()
            .find(|a| a.id == id && !a.models.is_empty())
            .map(|_| ())
    })
    .await;
    let a = h.account_of(&id).await;
    assert_eq!((a.email, a.plan, a.color), (None, None, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn update_account_sets_nickname_and_color_and_refuses_bad_names() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Old").await;
    let id = account.id.clone();
    let mut rx = h.engine.subscribe();

    h.engine
        .update_account(id.clone(), "  Work  ".into(), Some(AccountColor::Teal))
        .await
        .unwrap();
    let event = next(&mut rx, |e| match e {
        Event::Account { account } if account.id == id => Some(account.clone()),
        _ => None,
    })
    .await;
    assert_eq!(event.name, "Work");
    assert_eq!(event.color, Some(AccountColor::Teal));
    // The rest of the account is untouched.
    assert_eq!(event.state, AccountState::Ready);
    assert!(!event.models.is_empty());
    assert_eq!(event.email.as_deref(), Some("fake.user@example.com"));

    h.engine
        .update_account(id.clone(), "Work".into(), None)
        .await
        .unwrap();
    assert_eq!(h.account_of(&id).await.color, None);

    for bad in ["", "   ", &"x".repeat(61), "a\nb", "a\u{1b}[0m"] {
        let r = h.engine.update_account(id.clone(), bad.into(), None).await;
        assert!(matches!(r, Err(Error::Invalid(_))), "{bad:?}: {r:?}");
    }
    assert_eq!(h.account_of(&id).await.name, "Work");
    // The longest name that is allowed.
    h.engine
        .update_account(id.clone(), "x".repeat(60), None)
        .await
        .unwrap();
    let r = h
        .engine
        .update_account(AccountId("nope".into()), "A".into(), None)
        .await;
    assert!(matches!(r, Err(Error::NotFound(_))));
}

// ------------------------------------------------------------- login events

#[tokio::test(flavor = "multi_thread")]
async fn the_login_link_reaches_subscribers_and_is_not_kept() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    wrapper.set("login-mode", "hang");
    wrapper.set("status.json", r#"{"loggedIn":false}"#);
    let mut rx = h.engine.subscribe();
    let account = connect(&h, Provider::Claude, "A").await;
    let url = next(&mut rx, |e| match e {
        Event::LoginLink { account_id, url } if *account_id == account.id => Some(url.clone()),
        _ => None,
    })
    .await;
    assert_eq!(url.as_str(), "https://example.invalid/code?once=1");
    // Neither the snapshot nor the account carries it, and `Debug` hides it.
    let snapshot = serde_json::to_string(&h.engine.snapshot().await.unwrap()).unwrap();
    assert!(!snapshot.contains("once=1"));
    assert!(!format!("{url:?}").contains("example.invalid"));
    h.engine.cancel_login(account.id.clone()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_login_of_a_new_account_says_why_after_the_account_is_gone() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    wrapper.set("login-mode", "refuse");
    wrapper.set("status.json", r#"{"loggedIn":false}"#);
    let mut rx = h.engine.subscribe();
    let account = connect(&h, Provider::Claude, "Work").await;
    let id = account.id.clone();
    // The account goes first, then the reason arrives, with what the UI needs to show it.
    next(&mut rx, |e| {
        matches!(e, Event::AccountRemoved { account_id } if *account_id == id).then_some(())
    })
    .await;
    let (provider, name, reason) = next(&mut rx, failure_of(&id)).await;
    assert_eq!(
        (provider, name.as_str(), reason),
        (Provider::Claude, "Work", LoginFailure::Refused)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_login_of_an_existing_account_keeps_it_and_says_why() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    let account = h.account(Provider::Claude, "Work").await;
    let id = account.id.clone();
    wrapper.set("login-mode", "refuse");
    wrapper.set("status.json", r#"{"loggedIn":false}"#);
    let mut rx = h.engine.subscribe();
    h.engine.login_account(id.clone()).await.unwrap();
    let (_, name, reason) = next(&mut rx, failure_of(&id)).await;
    assert_eq!((name.as_str(), reason), ("Work", LoginFailure::Refused));
    let kept = h.account_of(&id).await;
    assert_eq!(kept.state, AccountState::Disconnected);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_nobody_finishes_times_out_and_says_so() {
    let mut h = Harness::with(|o| o.login_timeout = Duration::from_millis(300)).await;
    let wrapper = use_wrapper(&mut h).await;
    wrapper.set("login-mode", "hang");
    wrapper.set("status.json", r#"{"loggedIn":false}"#);
    let mut rx = h.engine.subscribe();
    let account = connect(&h, Provider::Claude, "Slow").await;
    let (_, _, reason) = next(&mut rx, failure_of(&account.id)).await;
    assert_eq!(reason, LoginFailure::TimedOut);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_program_is_its_own_reason() {
    let h = Harness::new().await;
    let mut settings = settings_with(&h.bins);
    settings
        .program_paths
        .insert("claude".into(), "/nonexistent/claude".into());
    h.engine.update_settings(settings).await.unwrap();
    let mut rx = h.engine.subscribe();
    let account = connect(&h, Provider::Claude, "A").await;
    let (_, _, reason) = next(&mut rx, failure_of(&account.id)).await;
    assert_eq!(reason, LoginFailure::ProgramMissing);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_login_is_not_a_failure() {
    let mut h = Harness::new().await;
    let wrapper = use_wrapper(&mut h).await;
    wrapper.set("login-mode", "hang");
    wrapper.set("status.json", r#"{"loggedIn":false}"#);
    let mut rx = h.engine.subscribe();
    let account = connect(&h, Provider::Claude, "A").await;
    next(&mut rx, |e| {
        matches!(e, Event::LoginLink { .. }).then_some(())
    })
    .await;
    h.engine.cancel_login(account.id.clone()).await.unwrap();
    let id = account.id.clone();
    next(&mut rx, |e| {
        matches!(e, Event::AccountRemoved { account_id } if *account_id == id).then_some(())
    })
    .await;
    // Everything the login task would ever send has been sent once the engine is closed.
    h.engine.shutdown().await;
    while let Ok(event) = rx.try_recv() {
        assert!(
            !matches!(event, Event::LoginFailed { .. }),
            "a cancel is not a failure"
        );
    }
}
