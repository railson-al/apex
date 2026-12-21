//! The adapters against the fake agent, through the real process path.

use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncReadExt;

use super::testing::{Run, config, ended, text_of, with_key};
use super::*;
use crate::model::{ActivityKind, Provider, RequestId, ToolStatus};

const BOTH: [Provider; 2] = [Provider::Claude, Provider::Codex];
const KEY: &str = "sk-SECRET-key-123456";

fn permission(events: &[AgentEvent]) -> Option<(RequestId, Activity, String)> {
    events.iter().find_map(|e| match e {
        AgentEvent::Permission {
            id,
            activity,
            detail,
        } => Some((id.clone(), activity.clone(), detail.clone())),
        _ => None,
    })
}

fn is_permission(e: &AgentEvent) -> bool {
    matches!(e, AgentEvent::Permission { .. })
}

#[tokio::test]
async fn a_full_turn_has_one_text_block_and_one_end() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let events = run.turn("[[say:hello]]").await;
        assert!(
            matches!(events.first(), Some(AgentEvent::SessionStarted { .. })),
            "{p:?} {events:?}"
        );
        assert_eq!(text_of(&events), "hello", "{p:?}");
        assert_eq!(
            events.iter().filter(|e| **e == AgentEvent::TextEnd).count(),
            1
        );
        assert_eq!(ended(&events), [&TurnEnd::Completed]);
        let rest = run.shutdown().await;
        assert_eq!(rest, [AgentEvent::Exited], "{p:?}");
    }
}

#[tokio::test]
async fn streamed_text_is_not_repeated_by_the_final_message() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let events = run.turn("[[stream:20]]").await;
        let expected: String = (0..20).map(|i| format!("w{i} ")).collect();
        assert_eq!(text_of(&events), expected, "{p:?}");
    }
}

#[tokio::test]
async fn permission_allow_and_deny_reach_the_agent() {
    for p in BOTH {
        for (decision, said) in [
            (PermissionDecision::Allow, "ran: echo hi"),
            (PermissionDecision::Deny, "denied: echo hi"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
            run.session.send("[[ask:echo hi]]").await.unwrap();
            let before = run.until(is_permission).await;
            let (id, activity, detail) = permission(&before).unwrap();
            assert_eq!(activity.kind, ActivityKind::Command, "{p:?}");
            assert_eq!(activity.target, "echo hi");
            assert_eq!(detail.lines().next(), Some("echo hi"));
            run.session.answer(&id, decision).await.unwrap();
            let after = run.until_turn_end().await;
            assert_eq!(text_of(&after), said, "{p:?} {after:?}");
            // A request is answered once.
            assert!(run.session.answer(&id, decision).await.is_err());
        }
    }
}

#[tokio::test]
async fn allow_for_session_only_asks_for_what_lasts_the_session() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        run.session
            .send("[[ask:echo hi]] [[show-answer]]")
            .await
            .unwrap();
        let (id, ..) = permission(&run.until(is_permission).await).unwrap();
        run.session
            .answer(&id, PermissionDecision::AllowForSession)
            .await
            .unwrap();
        let after = run.until_turn_end().await;
        let answer: Value = serde_json::from_str(
            text_of(&after)
                .lines()
                .last()
                .unwrap()
                .trim_start_matches("ran: echo hi"),
        )
        .unwrap();
        match p {
            Provider::Claude => {
                let updated = answer["updatedPermissions"].as_array().unwrap();
                assert_eq!(updated.len(), 1, "{answer}");
                assert_eq!(updated[0]["destination"], "session");
                assert_eq!(answer["updatedInput"]["command"], "echo hi");
            }
            // The fake offers no "remember" decision, so it is a plain accept; never an amendment.
            Provider::Codex => assert_eq!(answer["decision"], "accept"),
        }
    }
}

#[tokio::test]
async fn interrupt_ends_the_turn_and_the_session_takes_another() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        run.session.send("[[hang]]").await.unwrap();
        let started = run.until(|e| matches!(e, AgentEvent::ToolStarted(_))).await;
        let Some(AgentEvent::ToolStarted(call)) = started.last() else {
            panic!()
        };
        assert_eq!(call.activity.kind, ActivityKind::Command);
        assert_eq!(call.activity.target, "sleep 60");
        run.session.interrupt().await.unwrap();
        let events = run.until_turn_end().await;
        let failed = AgentEvent::ToolFinished {
            id: call.id.clone(),
            status: ToolStatus::Failed,
            added: None,
            removed: None,
        };
        let at = |e: &AgentEvent| events.iter().position(|x| x == e);
        assert!(
            at(&failed).unwrap() < at(&AgentEvent::TurnEnded(TurnEnd::Interrupted)).unwrap(),
            "{p:?} {events:?}"
        );
        assert_eq!(ended(&events), [&TurnEnd::Interrupted], "{p:?}");
        let again = run.turn("[[say:again]]").await;
        assert_eq!(text_of(&again), "again");
        assert_eq!(ended(&again), [&TurnEnd::Completed]);
    }
}

#[tokio::test]
async fn interrupting_a_pending_permission_cancels_it() {
    let p = Provider::Claude;
    let dir = tempfile::tempdir().unwrap();
    let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
    run.session.send("[[ask:echo hi]]").await.unwrap();
    let (id, ..) = permission(&run.until(is_permission).await).unwrap();
    run.session.interrupt().await.unwrap();
    let events = run.until_turn_end().await;
    assert!(
        events.contains(&AgentEvent::PermissionCancelled { id }),
        "{events:?}"
    );
    assert_eq!(ended(&events), [&TurnEnd::Interrupted]);
}

#[tokio::test]
async fn a_message_during_a_turn_is_steered_by_codex() {
    let p = Provider::Codex;
    let dir = tempfile::tempdir().unwrap();
    let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
    run.session.send("[[hang]]").await.unwrap();
    run.until(|e| matches!(e, AgentEvent::ToolStarted(_))).await;
    run.session.send("more").await.unwrap();
    run.session.interrupt().await.unwrap();
    let events = run.until_turn_end().await;
    assert_eq!(ended(&events), [&TurnEnd::Interrupted]);
    assert_eq!(text_of(&events), "steered: more");
}

#[tokio::test]
async fn claude_folds_a_message_sent_mid_turn_into_one_turn() {
    let p = Provider::Claude;
    let dir = tempfile::tempdir().unwrap();
    let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
    run.session
        .send("[[say:first]] [[wait-fold]]")
        .await
        .unwrap();
    run.until(|e| *e == AgentEvent::TextEnd).await;
    run.session.send("[[say:second]]").await.unwrap();
    let events = run.until_turn_end().await;
    assert_eq!(text_of(&events), "second");
    assert_eq!(ended(&events), [&TurnEnd::Completed]);
    // Idle again: the next message is a turn of its own, and nothing else is pending.
    let next = run.turn("[[say:third]]").await;
    assert_eq!(ended(&next), [&TurnEnd::Completed]);
    let rest = run.shutdown().await;
    assert_eq!(rest, [AgentEvent::Exited]);
}

#[tokio::test]
async fn resume_keeps_the_session_id() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let first = run.turn("[[say:one]]").await;
        let Some(AgentEvent::SessionStarted { session_id }) = first.first().cloned() else {
            panic!("{first:?}")
        };
        run.session.shutdown().await;
        let mut again = config(p, dir.path(), Access::Ask);
        again.resume = Some(session_id.clone());
        let mut run = Run::start(p, again).await;
        let second = run.turn("[[say:two]]").await;
        assert_eq!(
            second.first(),
            Some(&AgentEvent::SessionStarted { session_id }),
            "{p:?}"
        );
    }
}

#[tokio::test]
async fn a_crash_fails_the_turn_then_exits() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        run.session
            .send("[[stderr:boom happened]] [[crash]]")
            .await
            .unwrap();
        let events = run.rest().await;
        let [
            ..,
            AgentEvent::TurnEnded(TurnEnd::Failed(reason)),
            AgentEvent::Exited,
        ] = events.as_slice()
        else {
            panic!("{p:?} {events:?}")
        };
        assert!(
            reason.contains("exit status: 3") && reason.contains("boom happened"),
            "{reason}"
        );
        assert_eq!(ended(&events).len(), 1);
        assert!(run.session.send("late").await.is_err());
    }
}

#[tokio::test]
async fn a_limit_is_reported_once_and_cleared_on_the_next_good_turn() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let events = run.turn("[[limit:1900000000]]").await;
        let limits: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Limit { .. }))
            .collect();
        assert_eq!(
            limits,
            [&AgentEvent::Limit {
                resets_at: Some(1_900_000_000_000)
            }],
            "{p:?} {events:?}"
        );
        assert!(matches!(ended(&events)[..], [TurnEnd::Failed(_)]), "{p:?}");
        let next = run.turn("[[say:fine]]").await;
        assert!(next.contains(&AgentEvent::LimitCleared), "{p:?} {next:?}");
        assert_eq!(ended(&next), [&TurnEnd::Completed]);
    }
}

#[tokio::test]
async fn unknown_events_are_skipped() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let events = run.turn("[[unknown-event]] [[say:ok]]").await;
        assert_eq!(text_of(&events), "ok", "{p:?}");
        assert_eq!(ended(&events), [&TurnEnd::Completed]);
    }
}

#[tokio::test]
async fn read_only_cannot_write_and_never_asks() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("w.txt");
        let mut run = Run::start(p, config(p, dir.path(), Access::ReadOnly)).await;
        let events = run
            .turn(&format!("[[write:{}:data]]", target.display()))
            .await;
        assert!(!target.exists(), "{p:?}");
        assert!(!events.iter().any(is_permission), "{p:?}");
        let finished = events.iter().find_map(|e| match e {
            AgentEvent::ToolFinished { status, .. } => Some(*status),
            _ => None,
        });
        assert_eq!(finished, Some(ToolStatus::Failed), "{p:?} {events:?}");
        assert_eq!(ended(&events), [&TurnEnd::Completed]);
    }
}

#[tokio::test]
async fn ask_and_auto_edit_write_after_the_right_question() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let asked = dir.path().join("asked.txt");
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        run.session
            .send(format!("[[write:{}:one line]]", asked.display()))
            .await
            .unwrap();
        let (id, activity, _) = permission(&run.until(is_permission).await).unwrap();
        assert_eq!(activity.kind, ActivityKind::Edit);
        assert_eq!(
            activity.target, "asked.txt",
            "relative to the working directory"
        );
        run.session
            .answer(&id, PermissionDecision::Allow)
            .await
            .unwrap();
        let events = run.until_turn_end().await;
        assert_eq!(std::fs::read_to_string(&asked).unwrap(), "one line");
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: match events.iter().find_map(|e| match e {
                    AgentEvent::ToolFinished { id, .. } => Some(id.clone()),
                    _ => None,
                }) {
                    Some(id) => id,
                    None => panic!("{events:?}"),
                },
                status: ToolStatus::Done,
                added: Some(1),
                removed: if p == Provider::Codex { Some(0) } else { None },
            }),
            "{p:?} {events:?}"
        );

        let free = dir.path().join("free.txt");
        let mut run = Run::start(p, config(p, dir.path(), Access::AutoEdit)).await;
        let events = run.turn(&format!("[[write:{}:x]]", free.display())).await;
        assert!(!events.iter().any(is_permission), "{p:?}");
        assert!(free.exists());
    }
}

#[tokio::test]
async fn the_question_tool_is_refused_with_a_reason() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        let events = run.turn("[[askuser]] [[show-answer]]").await;
        assert!(!events.iter().any(is_permission), "{p:?}");
        let said = text_of(&events);
        assert!(said.starts_with("askuser: denied"), "{p:?} {said}");
        assert!(said.contains("plain text"), "{p:?} {said}");
    }
}

async fn report(p: Provider, c: SessionConfig) -> Value {
    let dir_guard = c.cwd.clone();
    let mut run = Run::start(p, c).await;
    let events = run.turn("[[env]]").await;
    drop(dir_guard);
    serde_json::from_str(&text_of(&events)).unwrap()
}

#[tokio::test]
async fn the_child_gets_the_account_dir_and_no_foreign_keys() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let c = config(p, dir.path(), Access::Ask);
        let account = dir.path().join("account").display().to_string();
        let r = report(p, c).await;
        assert_eq!(r["configDir"], account, "{p:?}");
        assert!(
            r["apiKeysSet"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| v == false),
            "{p:?} {r}"
        );
        assert_eq!(r["cwd"], dir.path().display().to_string());

        let r = report(p, with_key(config(p, dir.path(), Access::Ask), KEY)).await;
        let set = &r["apiKeysSet"];
        match p {
            // Claude reads the key from the environment, as its own login would.
            Provider::Claude => assert_eq!(set["ANTHROPIC_API_KEY"], true),
            Provider::Codex => {
                assert!(set.as_object().unwrap().values().all(|v| v == false), "{r}");
                assert_eq!(r["apiKeyLogin"], true);
                let args = r["args"].as_array().unwrap();
                assert!(
                    args.iter()
                        .any(|a| a == "cli_auth_credentials_store=ephemeral"),
                    "{args:?}"
                );
            }
        }
        assert!(!r.to_string().contains(KEY));
    }
}

#[tokio::test]
async fn codex_gets_the_policy_on_the_thread_and_the_prompt() {
    for (access, approval, sandbox) in [
        (Access::ReadOnly, "never", "read-only"),
        (Access::Ask, "on-request", "read-only"),
        (Access::AutoEdit, "on-request", "workspace-write"),
        (Access::Sandboxed, "on-request", "workspace-write"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut c = config(Provider::Codex, dir.path(), access);
        c.append_system_prompt = Some("be brief".into());
        c.effort = Some("high".into());
        let r = report(Provider::Codex, c).await;
        assert_eq!(r["approvalPolicy"], approval);
        assert_eq!(r["sandbox"], sandbox);
        assert_eq!(r["instructions"], "be brief");
        assert_eq!(r["model"], "fake-model");
        assert_eq!(r["effort"], "high");
    }
}

#[tokio::test]
async fn claude_args_follow_the_access() {
    for access in [
        Access::ReadOnly,
        Access::Ask,
        Access::AutoEdit,
        Access::Sandboxed,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut c = config(Provider::Claude, dir.path(), access);
        c.append_system_prompt = Some("be brief".into());
        let r = report(Provider::Claude, c).await;
        let args: Vec<&str> = r["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let after = |flag: &str| {
            args.iter()
                .position(|a| *a == flag)
                .and_then(|i| args.get(i + 1))
                .copied()
        };
        assert_eq!(after("--append-system-prompt"), Some("be brief"));
        assert_eq!(after("--model"), Some("fake-model"));
        assert_eq!(after("--tools").is_some(), access == Access::ReadOnly);
        assert_eq!(
            after("--settings").is_some(),
            matches!(access, Access::ReadOnly | Access::Sandboxed)
        );
        let mode = if matches!(access, Access::AutoEdit | Access::Sandboxed) {
            "acceptEdits"
        } else {
            "default"
        };
        assert_eq!(after("--permission-mode"), Some(mode));
        assert!(
            after("--disallowedTools")
                .unwrap()
                .contains("Bash(git push *)")
        );
    }
}

#[tokio::test]
async fn the_key_never_appears_in_debug_errors_raw_lines_or_events() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let c = with_key(config(p, dir.path(), Access::Ask), KEY);
        assert!(!format!("{c:?}").contains(KEY));
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = lines.clone();
        let mut c = c;
        c.raw_sink = Some(RawSink::new(move |_, l| {
            sink.lock().unwrap().push(l.to_owned())
        }));
        let mut run = Run::start(p, c).await;
        let events = run
            .turn(&format!(
                "[[echo-env:ANTHROPIC_API_KEY]] [[stderr:leak {KEY}]] [[say:{KEY}]] [[crash]]"
            ))
            .await;
        events
            .iter()
            .for_each(|e| assert!(!format!("{e:?}").contains(KEY), "{e:?}"));
        let rest = run.rest().await;
        rest.iter()
            .for_each(|e| assert!(!format!("{e:?}").contains(KEY), "{e:?}"));
        let all = lines.lock().unwrap().join("\n");
        assert!(!all.contains(KEY), "{p:?} raw lines leaked the key");
        assert!(
            all.contains("leak ***"),
            "stderr is logged, redacted: {all}"
        );
        if p == Provider::Codex {
            assert!(
                all.contains("account/login/start"),
                "the login line is logged without its key"
            );
        }
        let reason = rest.iter().find_map(|e| match e {
            AgentEvent::TurnEnded(TurnEnd::Failed(r)) => Some(r.clone()),
            _ => None,
        });
        assert!(reason.is_none_or(|r| r.contains("leak ***") || !r.contains(KEY)));
    }
}

fn fifo(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("child.fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    path
}

/// Reads the FIFO the grandchild holds as its stdout: EOF means the grandchild is dead.
fn watch(path: std::path::PathBuf) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut f = tokio::fs::File::open(path).await.unwrap();
        let mut sink = Vec::new();
        f.read_to_end(&mut sink).await.unwrap();
    })
}

async fn with_grandchild(p: Provider, dir: &std::path::Path) -> (Run, tokio::task::JoinHandle<()>) {
    let path = fifo(dir);
    let watcher = watch(path.clone());
    let mut run = Run::start(p, config(p, dir, Access::Ask)).await;
    run.session
        .send(format!("[[spawn-child:{}]] [[hang]]", path.display()))
        .await
        .unwrap();
    run.until(|e| matches!(e, AgentEvent::ToolStarted(_))).await;
    (run, watcher)
}

#[tokio::test]
async fn shutdown_kills_the_grandchildren_and_ends_the_turn() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let (run, watcher) = with_grandchild(p, dir.path()).await;
        let rest = run.shutdown().await;
        assert!(
            matches!(
                rest.as_slice(),
                [
                    ..,
                    AgentEvent::TurnEnded(TurnEnd::Interrupted),
                    AgentEvent::Exited
                ]
            ),
            "{p:?} {rest:?}"
        );
        tokio::time::timeout(Duration::from_secs(20), watcher)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn dropping_the_session_kills_the_grandchildren() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let (run, watcher) = with_grandchild(p, dir.path()).await;
        drop(run.session);
        tokio::time::timeout(Duration::from_secs(20), watcher)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_consumer_that_does_not_read_cannot_block_the_control_calls() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let mut run = Run::start(p, config(p, dir.path(), Access::Ask)).await;
        // More events than the channel holds, then a turn that never ends.
        let says = "[[say:a]]".repeat(600);
        let wait = |d| Duration::from_secs(d);
        tokio::time::timeout(wait(10), run.session.send(format!("{says}[[hang]]")))
            .await
            .unwrap()
            .unwrap();
        // Nobody reads: wait until the channel is full, the adapter is now holding events back.
        tokio::time::timeout(wait(30), async {
            while run.rx.len() < EVENT_CAPACITY {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        tokio::time::timeout(wait(10), run.session.send("[[say:later]]"))
            .await
            .unwrap()
            .unwrap();
        let unknown = RequestId("nope".into());
        assert!(
            tokio::time::timeout(
                wait(10),
                run.session.answer(&unknown, PermissionDecision::Allow)
            )
            .await
            .unwrap()
            .is_err()
        );
        tokio::time::timeout(wait(10), run.session.interrupt())
            .await
            .unwrap()
            .unwrap();
        // Reading again, everything arrives and the interrupt took effect.
        let events = run.until_turn_end().await;
        assert!(
            events.iter().filter(|e| **e == AgentEvent::TextEnd).count() >= 500,
            "{p:?}"
        );
        assert_eq!(ended(&events), [&TurnEnd::Interrupted], "{p:?}");
        tokio::time::timeout(wait(20), run.shutdown())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn probe_lists_models_and_login_state() {
    for p in BOTH {
        let dir = tempfile::tempdir().unwrap();
        let c = config(p, dir.path(), Access::Ask);
        let probe = probe(p, &c.program, &c.env).await.unwrap();
        assert!(probe.logged_in, "{p:?}");
        let ids: Vec<&str> = probe.models.iter().map(|m| m.id.as_str()).collect();
        match p {
            Provider::Claude => assert_eq!(ids, ["opus", "sonnet", "fable", "haiku"]),
            Provider::Codex => {
                assert_eq!(
                    ids.len(),
                    9,
                    "two pages, the hidden model left out: {ids:?}"
                );
                assert!(!ids.contains(&"hidden-model"));
            }
        }
        assert!(probe.models.iter().all(|m| !m.efforts.is_empty()));

        std::fs::write(dir.path().join("account/fake-logged-out"), "").unwrap();
        assert!(
            !super::probe(p, &c.program, &c.env).await.unwrap().logged_in,
            "{p:?}"
        );
    }
}

#[tokio::test]
async fn probe_with_a_key_logs_in_without_leaking_it() {
    let dir = tempfile::tempdir().unwrap();
    let c = with_key(config(Provider::Codex, dir.path(), Access::Ask), KEY);
    let found = probe(Provider::Codex, &c.program, &c.env).await.unwrap();
    assert!(found.logged_in);
}
