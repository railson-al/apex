use std::path::PathBuf;

use asaf_agents::{adapter_for, runner, status::logged_in, CommandSpec};
use asaf_protocol::{AgentEvent, AgentKind};

fn parse_fixture(kind: AgentKind) -> Vec<AgentEvent> {
    let raw = std::fs::read_to_string(format!(
        "{}/tests/fixtures/{}.jsonl",
        env!("CARGO_MANIFEST_DIR"),
        kind.as_str()
    ))
    .unwrap();
    let a = adapter_for(kind);
    raw.lines().flat_map(|l| a.parse_line(l)).collect()
}

fn texts(ev: &[AgentEvent]) -> Vec<String> {
    ev.iter()
        .filter_map(|e| match e {
            AgentEvent::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn every_adapter_yields_session_text_tool_and_usage() {
    for kind in AgentKind::ALL {
        let ev = parse_fixture(kind);
        assert!(
            matches!(ev.first(), Some(AgentEvent::SessionStarted { session_id }) if !session_id.is_empty()),
            "{kind:?}: {ev:?}"
        );
        assert!(texts(&ev).contains(&"Pronto.".to_string()), "{kind:?}");
        assert!(
            ev.iter().any(|e| matches!(e, AgentEvent::ToolUse { .. })),
            "{kind:?}"
        );
        assert!(
            ev.iter().any(
                |e| matches!(e, AgentEvent::ToolResult { output } if output.contains("a.txt"))
            ),
            "{kind:?}"
        );
        assert!(
            ev.iter()
                .any(|e| matches!(e, AgentEvent::Usage { input_tokens, .. } if *input_tokens > 0)),
            "{kind:?}"
        );
    }
}

#[test]
fn claude_reports_cost() {
    let ev = parse_fixture(AgentKind::Claude);
    assert!(ev.contains(&AgentEvent::Usage {
        input_tokens: 100,
        output_tokens: 20,
        cost_usd: Some(0.012)
    }));
    assert_eq!(ev.last(), Some(&AgentEvent::Done));
}

#[test]
fn garbage_lines_are_ignored() {
    for kind in AgentKind::ALL {
        let a = adapter_for(kind);
        assert!(a.parse_line("not json").is_empty());
        assert!(a.parse_line("").is_empty());
        assert!(a
            .parse_line(r#"{"type":"unknown"}"#)
            .iter()
            .all(|e| matches!(e, AgentEvent::SessionStarted { .. })));
    }
}

#[test]
fn commands_include_resume_and_protect_prompt() {
    let cwd = PathBuf::from("/tmp");
    for kind in AgentKind::ALL {
        let a = adapter_for(kind);
        let c = a.command("--help me", Some("S1"), cwd.clone());
        assert_eq!(c.program, a.binary());
        assert!(c.args.contains(&"S1".to_string()), "{kind:?} resume");
        let last = c.args.last().unwrap();
        assert!(!last.starts_with('-'), "{kind:?} prompt virou flag: {last}");
        assert!(!a
            .command("oi", None, cwd.clone())
            .args
            .contains(&"S1".to_string()));
    }
}

#[test]
fn login_detection_by_credential_files() {
    let home = tempfile::tempdir().unwrap();
    let paths = vec![
        home.path().join("a/auth.json"),
        home.path().join("b/auth.json"),
    ];
    assert_eq!(logged_in(&paths), Some(false));
    std::fs::create_dir(home.path().join("b")).unwrap();
    std::fs::write(&paths[1], "{}").unwrap();
    assert_eq!(logged_in(&paths), Some(true));
    assert_eq!(logged_in(&[]), None);
}

#[cfg(unix)]
#[tokio::test]
async fn runner_streams_fake_cli_output() {
    let fixture = format!("{}/tests/fixtures/codex.jsonl", env!("CARGO_MANIFEST_DIR"));
    let spec = CommandSpec {
        program: "cat".into(),
        args: vec![fixture],
        cwd: PathBuf::from("/tmp"),
    };
    let mut h = runner::spawn(adapter_for(AgentKind::Codex), spec);
    let mut got = vec![];
    while let Some(e) = h.events.recv().await {
        got.push(e);
    }
    assert_eq!(got.iter().filter(|e| **e == AgentEvent::Done).count(), 1);
    assert_eq!(got.last(), Some(&AgentEvent::Done));
    assert!(texts(&got).contains(&"Pronto.".to_string()));
}

#[cfg(unix)]
#[tokio::test]
async fn runner_reports_missing_binary_and_failures() {
    let spec = CommandSpec {
        program: "asaf-nao-existe".into(),
        args: vec![],
        cwd: PathBuf::from("/tmp"),
    };
    let mut h = runner::spawn(adapter_for(AgentKind::Claude), spec);
    assert!(matches!(
        h.events.recv().await,
        Some(AgentEvent::Error { .. })
    ));
    assert_eq!(h.events.recv().await, Some(AgentEvent::Done));

    let spec = CommandSpec {
        program: "sh".into(),
        args: vec!["-c".into(), "echo boom >&2; exit 3".into()],
        cwd: PathBuf::from("/tmp"),
    };
    let mut h = runner::spawn(adapter_for(AgentKind::Claude), spec);
    match h.events.recv().await {
        Some(AgentEvent::Error { message }) => assert!(message.contains("boom")),
        other => panic!("{other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn runner_can_be_cancelled() {
    let spec = CommandSpec {
        program: "sleep".into(),
        args: vec!["30".into()],
        cwd: PathBuf::from("/tmp"),
    };
    let mut h = runner::spawn(adapter_for(AgentKind::Claude), spec);
    h.cancel.send(()).unwrap();
    let t = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut v = vec![];
        while let Some(e) = h.events.recv().await {
            v.push(e);
        }
        v
    })
    .await
    .expect("não cancelou");
    assert_eq!(t.last(), Some(&AgentEvent::Done));
}
