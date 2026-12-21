// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::PathBuf;

use apex_core::model::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    value: T,
    wire: serde_json::Value,
) {
    assert_eq!(serde_json::to_value(&value).unwrap(), wire);
    assert_eq!(serde_json::from_value::<T>(wire).unwrap(), value);
}

fn selection() -> Selection {
    Selection {
        account_id: AccountId("a1".into()),
        model: "sonnet".into(),
        effort: None,
    }
}

#[test]
fn tagged_enums_keep_their_wire_shape() {
    round_trip(AccountState::Ready, json!({"type": "ready"}));
    round_trip(
        AccountState::Limited { resets_at: Some(5) },
        json!({"type": "limited", "resets_at": 5}),
    );
    round_trip(
        Note::InQueue { position: 2 },
        json!({"type": "in_queue", "position": 2}),
    );
    round_trip(
        Note::WaitingAccount {
            account_id: AccountId("a1".into()),
            resets_at: None,
        },
        json!({"type": "waiting_account", "account_id": "a1", "resets_at": null}),
    );
    round_trip(
        Note::Working {
            activity: Some(Activity {
                kind: ActivityKind::Edit,
                target: "a.rs".into(),
            }),
        },
        json!({"type": "working", "activity": {"kind": "edit", "target": "a.rs"}}),
    );
    round_trip(
        Note::NotReady {
            missing: Missing::Remote,
        },
        json!({"type": "not_ready", "missing": "remote"}),
    );
    round_trip(
        Note::WorktreeKept {
            path: PathBuf::from("/w"),
        },
        json!({"type": "worktree_kept", "path": "/w"}),
    );
    round_trip(
        ItemBody::StageStart {
            stage: AgentStage::Review,
            selection: selection(),
        },
        json!({"type": "stage_start", "stage": "review",
            "selection": {"accountId": "a1", "model": "sonnet", "effort": null}}),
    );
    round_trip(
        ItemBody::Plan {
            plan: Plan {
                steps: vec!["s".into()],
                files: vec![],
                tests: vec![],
            },
        },
        json!({"type": "plan", "plan": {"steps": ["s"], "files": [], "tests": []}}),
    );
    round_trip(
        Event::TextDelta {
            thread_id: ThreadId("t".into()),
            item_id: ItemId("i".into()),
            text: "x".into(),
        },
        json!({"type": "text_delta", "thread_id": "t", "item_id": "i", "text": "x"}),
    );
    round_trip(Event::Reload, json!({"type": "reload"}));
}

#[test]
fn plain_enums_and_ids_use_the_documented_spelling() {
    round_trip(Stage::Implementation, json!("implementation"));
    round_trip(
        PermissionDecision::AllowForSession,
        json!("allow_for_session"),
    );
    round_trip(Permission::Full, json!("full"));
    round_trip(Language::PtBr, json!("pt-BR"));
    round_trip(KeepDone::Days90, json!("days90"));
    round_trip(ProjectId("p".into()), json!("p"));
}

#[test]
fn settings_fill_missing_fields_with_defaults() {
    let settings: Settings = serde_json::from_value(json!({"theme": "dark"})).unwrap();
    assert_eq!(
        settings,
        Settings {
            theme: Theme::Dark,
            ..Settings::default()
        }
    );
    assert_eq!(
        serde_json::to_value(&settings).unwrap()["codeFont"],
        "geist_mono"
    );
    // Settings saved before the default permission existed start new threads with full access.
    assert_eq!(settings.default_permission, Permission::Full);
    let asking: Settings = serde_json::from_value(json!({"defaultPermission": "ask"})).unwrap();
    assert_eq!(asking.default_permission, Permission::Ask);
}

#[test]
fn stage_maps_and_read_only_rule() {
    assert_eq!(Stage::from(AgentStage::Planning), Stage::Planning);
    assert!(AgentStage::Searching.read_only() && AgentStage::Planning.read_only());
    assert!(!AgentStage::Implementation.read_only() && !AgentStage::Review.read_only());
}

#[test]
fn account_identity_has_a_stable_wire_shape_and_old_accounts_still_load() {
    round_trip(AccountColor::Teal, json!("teal"));
    round_trip(LoginFailure::TimedOut, json!("timed_out"));
    round_trip(LoginFailure::ProgramMissing, json!("program_missing"));
    let account = Account {
        id: AccountId("a".into()),
        provider: Provider::Codex,
        kind: AccountKind::Subscription,
        name: "Home".into(),
        slots: 1,
        in_use: 0,
        state: AccountState::Ready,
        models: Vec::new(),
        email: Some("ana@example.com".into()),
        plan: Some("plus".into()),
        color: Some(AccountColor::Pink),
    };
    let wire = serde_json::to_value(&account).unwrap();
    assert_eq!(wire["email"], "ana@example.com");
    assert_eq!(wire["plan"], "plus");
    assert_eq!(wire["color"], "pink");
    // A row saved before the fields existed.
    let old = json!({"id": "a", "provider": "codex", "kind": "subscription", "name": "Home",
        "slots": 1, "inUse": 0, "state": {"type": "ready"}, "models": []});
    let loaded: Account = serde_json::from_value(old).unwrap();
    assert_eq!(
        (loaded.email, loaded.plan, loaded.color),
        (None, None, None)
    );
    // A log line that prints an account or an event never carries the address or the link.
    let shown = format!(
        "{account:?} {:?}",
        Event::Account {
            account: account.clone()
        }
    );
    assert!(!shown.contains("ana@example.com"), "{shown}");
}

#[test]
fn a_login_link_is_only_an_http_or_https_link_and_never_printed() {
    let url = LoginUrl::parse("https://example.com/oauth?code=secret").unwrap();
    assert_eq!(url.as_str(), "https://example.com/oauth?code=secret");
    assert!(LoginUrl::parse("http://localhost:1455/auth").is_some());
    for bad in [
        "",
        "https://",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ftp://x/y",
        "https://a\u{1b}[0m b",
    ] {
        assert!(LoginUrl::parse(bad).is_none(), "{bad:?}");
    }
    assert!(serde_json::from_value::<LoginUrl>(json!("javascript:alert(1)")).is_err());
    let event = Event::LoginLink {
        account_id: AccountId("a".into()),
        url,
    };
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({"type": "login_link", "account_id": "a", "url": "https://example.com/oauth?code=secret"})
    );
    assert!(!format!("{event:?}").contains("secret"));
    round_trip(
        Event::LoginFailed {
            account_id: AccountId("a".into()),
            provider: Provider::Claude,
            name: "Work".into(),
            reason: LoginFailure::Refused,
        },
        json!({"type": "login_failed", "account_id": "a", "provider": "claude", "name": "Work", "reason": "refused"}),
    );
}
