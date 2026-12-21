// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Drives the fake agent the way the adapters will: over its stdin and stdout.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use apex_core::platform::{ProcessTree, clean_env};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(20);
const FAKE: &str = env!("CARGO_BIN_EXE_fake-agent");

struct Session {
    tree: ProcessTree,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Session {
    fn spawn(args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Self {
        let mut cmd = Command::new(FAKE);
        clean_env(&mut cmd);
        cmd.args(args).current_dir(dir).envs(env.iter().copied());
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut tree = ProcessTree::spawn(&mut cmd).unwrap();
        let stdin = tree.child.stdin.take().unwrap();
        let lines = BufReader::new(tree.child.stdout.take().unwrap()).lines();
        Self { tree, stdin, lines }
    }

    fn claude(dir: &Path, extra: &[&str]) -> Self {
        let base = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ];
        Self::spawn(&[base.as_slice(), extra].concat(), dir, &[])
    }

    fn codex(dir: &Path) -> Self {
        Self::spawn(&["app-server"], dir, &[])
    }

    async fn send(&mut self, message: Value) {
        self.stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    /// The next message, or None when the program closed stdout.
    async fn recv(&mut self) -> Option<Value> {
        let line = timeout(LONG, self.lines.next_line())
            .await
            .expect("no message in time")
            .unwrap()?;
        Some(serde_json::from_str(&line).unwrap())
    }

    /// Every message up to and including the first one that matches.
    async fn until(&mut self, found: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        while let Some(message) = self.recv().await {
            let hit = found(&message);
            seen.push(message);
            if hit {
                return seen;
            }
        }
        panic!("output ended before the expected message: {seen:#?}");
    }

    async fn next_where(&mut self, found: impl Fn(&Value) -> bool) -> Value {
        self.until(found).await.pop().unwrap()
    }
}

// ----------------------------------------------------------------- Claude Code

fn user(text: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
}

fn is_type(kind: &'static str) -> impl Fn(&Value) -> bool {
    move |m| m["type"] == kind
}

async fn claude_decide(session: &mut Session, behavior: &str) -> Value {
    let request = session
        .next_where(|m| m["request"]["subtype"] == "can_use_tool")
        .await;
    let response =
        json!({"behavior": behavior, "updatedInput": request["request"]["input"], "message": "no"});
    session
        .send(json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": request["request_id"], "response": response}}))
        .await;
    request
}

#[tokio::test]
async fn claude_asks_before_writing_and_obeys_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &["--permission-mode", "default"]);
    s.send(json!({"type": "control_request", "request_id": "i1", "request": {"subtype": "initialize"}})).await;
    let init = s.next_where(is_type("control_response")).await;
    assert_eq!(init["response"]["request_id"], "i1");
    assert!(
        init["response"]["response"]["models"]
            .as_array()
            .is_some_and(|m| !m.is_empty())
    );

    s.send(user("[[write:a.txt:hi]] [[say:written]]")).await;
    let request = claude_decide(&mut s, "allow").await;
    assert_eq!(request["request"]["tool_name"], "Write");
    assert_eq!(request["request"]["input"]["content"], "hi");
    let done = s.next_where(is_type("result")).await;
    assert_eq!(done["is_error"], false);
    assert_eq!(done["result"], "written");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hi"
    );

    // A second turn in the same process keeps the session; a denial leaves the file alone.
    s.send(user("[[write:b.txt:no]]")).await;
    claude_decide(&mut s, "deny").await;
    let turn = s.until(is_type("result")).await;
    let tool_result = turn.iter().find(|m| m["type"] == "user").unwrap();
    assert_eq!(tool_result["message"]["content"][0]["is_error"], true);
    assert!(!dir.path().join("b.txt").exists());
    assert_eq!(turn.last().unwrap()["session_id"], done["session_id"]);
}

#[tokio::test]
async fn claude_ask_directive_reports_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &[]);
    s.send(user("[[ask:rm -rf x]]")).await;
    let request = claude_decide(&mut s, "deny").await;
    assert_eq!(request["request"]["tool_name"], "Bash");
    assert_eq!(request["request"]["input"]["command"], "rm -rf x");
    assert_eq!(
        s.next_where(is_type("result")).await["result"],
        "denied: rm -rf x"
    );
}

#[tokio::test]
async fn claude_accept_edits_writes_without_asking_and_read_only_tools_cannot() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &["--permission-mode", "acceptEdits"]);
    s.send(user("[[write:a.txt:hi]]")).await;
    let turn = s.until(is_type("result")).await;
    assert!(turn.iter().all(|m| m["type"] != "control_request"));
    assert!(dir.path().join("a.txt").exists());

    let mut s = Session::claude(
        dir.path(),
        &[
            "--permission-mode",
            "acceptEdits",
            "--tools",
            "Read,WebSearch",
        ],
    );
    s.send(user("[[write:blocked.txt:x]]")).await;
    let turn = s.until(is_type("result")).await;
    assert!(
        turn.iter()
            .any(|m| m["message"]["content"][0]["is_error"] == true)
    );
    assert!(!dir.path().join("blocked.txt").exists());
}

#[tokio::test]
async fn claude_interrupt_ends_the_turn_and_the_process_takes_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &["--resume", "session-7"]);
    s.send(user("[[say:first]] [[hang]]")).await;
    let init = s.next_where(|m| m["subtype"] == "init").await;
    assert_eq!(init["session_id"], "session-7");
    s.until(|m| m["event"]["delta"]["text"] == "first").await;
    s.send(
        json!({"type": "control_request", "request_id": "x1", "request": {"subtype": "interrupt"}}),
    )
    .await;
    let ack = s.next_where(is_type("control_response")).await;
    assert_eq!(ack["response"]["request_id"], "x1");
    assert_eq!(ack["response"]["response"]["still_queued"], json!([]));
    // As in claude_interrupt.jsonl: the running tool fails, the user text names it, then the result.
    let tool = s
        .next_where(|m| m["message"]["content"][0]["type"] == "tool_result")
        .await;
    assert_eq!(tool["message"]["content"][0]["is_error"], true);
    let note = s.next_where(is_type("user")).await;
    assert_eq!(
        note["message"]["content"][0]["text"],
        "[Request interrupted by user for tool use]"
    );
    let result = s.next_where(is_type("result")).await;
    assert_eq!(result["is_error"], true);
    assert_eq!(result["subtype"], "error_during_execution");
    assert_eq!(result["terminal_reason"], "aborted_tools");

    s.send(user("[[say:again]]")).await;
    let result = s.next_where(is_type("result")).await;
    assert_eq!(
        (result["result"].as_str(), result["session_id"].as_str()),
        (Some("again"), Some("session-7"))
    );
}

#[tokio::test]
async fn claude_limit_stream_unknown_event_and_prompt_as_plain_string() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &[]);
    s.send(json!({"type": "user", "message": {"role": "user", "content": "[[stream:3]] [[unknown-event]] [[limit:1800000000]]"}})).await;
    let turn = s.until(is_type("result")).await;
    let deltas = turn
        .iter()
        .filter(|m| m["event"]["delta"]["type"] == "text_delta")
        .count();
    assert_eq!(deltas, 3);
    assert!(turn.iter().any(|m| m["type"] == "fake_unknown_event"));
    let limit = turn
        .iter()
        .find(|m| m["type"] == "rate_limit_event")
        .unwrap();
    assert_eq!(limit["rate_limit_info"]["status"], "rejected");
    assert_eq!(limit["rate_limit_info"]["resetsAt"], 1_800_000_000);
    assert_eq!(turn.last().unwrap()["is_error"], true);
}

#[tokio::test]
async fn claude_env_report_hides_keys_and_shows_the_chosen_account() {
    let dir = tempfile::tempdir().unwrap();
    let args = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
    ];
    let env = [
        ("CLAUDE_CONFIG_DIR", "/accounts/work"),
        ("ANTHROPIC_API_KEY", "secret-value"),
    ];
    let mut s = Session::spawn(&args, dir.path(), &env);
    s.send(user("[[env]]")).await;
    let text = s.next_where(is_type("result")).await["result"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!text.contains("secret-value"));
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["configDir"], "/accounts/work");
    assert_eq!(report["apiKeysSet"]["ANTHROPIC_API_KEY"], true);
    assert_eq!(
        report["apiKeysSet"]["OPENAI_API_KEY"], false,
        "clean_env removed it"
    );
    assert_eq!(report["args"][0], "-p");
}

#[tokio::test]
async fn claude_crash_exits_with_code_3() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &[]);
    s.send(user("[[crash]]")).await;
    assert_eq!(s.tree.wait().await.unwrap().code(), Some(3));
}

#[tokio::test]
async fn killing_the_tree_ends_the_grandchild_the_agent_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::claude(dir.path(), &[]);
    s.send(user("[[spawn-child]] [[hang]]")).await;
    let says = s
        .next_where(|m| m["result"].is_null() && m["message"]["content"][0]["text"].is_string())
        .await;
    let text = says["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("child pid "), "{text}");
    s.tree.kill_tree(Duration::from_secs(5)).await.unwrap();
    // The sleep shares our stdout pipe: the stream only ends when it is dead too.
    while s.recv().await.is_some() {}
}

// ----------------------------------------------------------------------- Codex

async fn rpc(s: &mut Session, id: u64, method: &str, params: Value) -> Value {
    s.send(json!({"id": id, "method": method, "params": params}))
        .await;
    s.next_where(|m| m["id"] == id && m.get("method").is_none())
        .await
}

async fn codex_thread(s: &mut Session, dir: &Path, approval: &str, sandbox: &str) -> String {
    rpc(
        s,
        1,
        "initialize",
        json!({"clientInfo": {"name": "test", "version": "0"}}),
    )
    .await;
    s.send(json!({"method": "initialized"})).await;
    let models = rpc(s, 2, "model/list", json!({})).await;
    assert!(
        models["result"]["data"]
            .as_array()
            .is_some_and(|m| !m.is_empty())
    );
    let started = rpc(
        s,
        3,
        "thread/start",
        json!({"cwd": dir, "approvalPolicy": approval, "sandbox": sandbox}),
    )
    .await;
    started["result"]["thread"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn codex_turn(s: &mut Session, thread: &str, id: u64, text: &str) {
    let params =
        json!({"threadId": thread, "input": [{"type": "text", "text": text, "text_elements": []}]});
    let started = rpc(s, id, "turn/start", params).await;
    assert_eq!(started["result"]["turn"]["status"], "inProgress");
}

fn completed(m: &Value) -> bool {
    m["method"] == "turn/completed"
}

async fn codex_decide(s: &mut Session, method: &str, decision: &str) -> Value {
    let request = s.next_where(|m| m["method"] == method).await;
    s.send(json!({"id": request["id"], "result": {"decision": decision}}))
        .await;
    request
}

#[tokio::test]
async fn codex_asks_in_a_read_only_sandbox_and_obeys_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::codex(dir.path());
    let thread = codex_thread(&mut s, dir.path(), "untrusted", "read-only").await;

    codex_turn(&mut s, &thread, 10, "[[write:a.txt:hi]]").await;
    let request = codex_decide(&mut s, "item/fileChange/requestApproval", "accept").await;
    assert_eq!(request["params"]["threadId"], thread);
    let turn = s.until(completed).await;
    assert_eq!(
        turn.last().unwrap()["params"]["turn"]["status"],
        "completed"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hi"
    );

    codex_turn(&mut s, &thread, 11, "[[write:b.txt:no]]").await;
    codex_decide(&mut s, "item/fileChange/requestApproval", "decline").await;
    let turn = s.until(completed).await;
    assert!(
        turn.iter()
            .any(|m| m["params"]["item"]["status"] == "declined")
    );
    assert!(!dir.path().join("b.txt").exists());

    codex_turn(&mut s, &thread, 12, "[[ask:make build]]").await;
    let request = codex_decide(&mut s, "item/commandExecution/requestApproval", "accept").await;
    assert_eq!(request["params"]["kind"], "command");
    let turn = s.until(completed).await;
    assert!(
        turn.iter()
            .any(|m| m["params"]["delta"] == "ran: make build")
    );
}

#[tokio::test]
async fn codex_workspace_write_needs_no_approval_and_never_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::codex(dir.path());
    let thread = codex_thread(&mut s, dir.path(), "on-request", "workspace-write").await;
    codex_turn(&mut s, &thread, 10, "[[write:a.txt:hi]]").await;
    let turn = s.until(completed).await;
    assert!(
        turn.iter()
            .all(|m| m["method"] != "item/fileChange/requestApproval")
    );
    assert!(dir.path().join("a.txt").exists());

    let mut s = Session::codex(dir.path());
    let thread = codex_thread(&mut s, dir.path(), "never", "read-only").await;
    codex_turn(&mut s, &thread, 10, "[[write:c.txt:x]] [[ask:ls]]").await;
    let turn = s.until(completed).await;
    assert!(
        turn.iter()
            .all(|m| m.get("id").is_none() || m.get("method").is_none()),
        "no server request"
    );
    assert!(!dir.path().join("c.txt").exists());
    assert!(turn.iter().any(|m| m["params"]["delta"] == "denied: ls"));
}

#[tokio::test]
async fn codex_interrupt_resume_and_unknown_method() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::codex(dir.path());
    let thread = codex_thread(&mut s, dir.path(), "on-request", "workspace-write").await;
    codex_turn(
        &mut s,
        &thread,
        10,
        "[[unknown-event]] [[say:first]] [[hang]]",
    )
    .await;
    s.until(|m| m["params"]["delta"] == "first").await;
    s.send(json!({"id": 11, "method": "turn/interrupt", "params": {"threadId": thread, "turnId": "t"}})).await;
    let turn = s.until(completed).await;
    assert!(
        turn.iter()
            .any(|m| m["id"] == 11 && m["result"].is_object())
    );
    assert_eq!(
        turn.last().unwrap()["params"]["turn"]["status"],
        "interrupted"
    );
    codex_turn(&mut s, &thread, 12, "[[say:again]]").await;
    s.until(completed).await;

    assert!(rpc(&mut s, 13, "nope/nothing", json!({})).await["error"]["code"].is_i64());
    let resumed = rpc(
        &mut s,
        14,
        "thread/resume",
        json!({"threadId": "old-thread"}),
    )
    .await;
    assert_eq!(resumed["result"]["thread"]["id"], "old-thread");
    codex_turn(&mut s, "old-thread", 15, "[[say:back]]").await;
    let turn = s.until(completed).await;
    assert_eq!(turn.last().unwrap()["params"]["threadId"], "old-thread");
}

#[tokio::test]
async fn codex_limit_marks_the_account_and_env_reports_the_account_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::spawn(
        &["app-server"],
        dir.path(),
        &[("CODEX_HOME", "/accounts/codex"), ("OPENAI_API_KEY", "k")],
    );
    let thread = codex_thread(&mut s, dir.path(), "on-request", "workspace-write").await;
    codex_turn(&mut s, &thread, 10, "[[env]]").await;
    let turn = s.until(completed).await;
    let said = turn
        .iter()
        .find(|m| m["method"] == "item/agentMessage/delta")
        .unwrap();
    let report: Value = serde_json::from_str(said["params"]["delta"].as_str().unwrap()).unwrap();
    assert_eq!(report["configDir"], "/accounts/codex");
    assert_eq!(report["apiKeysSet"]["OPENAI_API_KEY"], true);

    codex_turn(&mut s, &thread, 11, "[[limit:1800000000]]").await;
    let turn = s.until(completed).await;
    let error = turn.iter().find(|m| m["method"] == "error").unwrap();
    assert_eq!(
        error["params"]["error"]["codexErrorInfo"],
        "usageLimitExceeded"
    );
    assert_eq!(turn.last().unwrap()["params"]["turn"]["status"], "failed");
    let limits = rpc(&mut s, 12, "account/rateLimits/read", json!({})).await;
    assert_eq!(
        limits["result"]["rateLimits"]["rateLimitReachedType"],
        "rate_limit_reached"
    );
    assert_eq!(
        limits["result"]["rateLimits"]["primary"]["resetsAt"],
        1_800_000_000
    );
}

// -------------------------------------------------------------- login commands

async fn run(args: &[&str], dir: &Path, config: (&str, &Path)) -> (Option<i32>, String) {
    let mut cmd = Command::new(FAKE);
    clean_env(&mut cmd);
    let out = cmd
        .args(args)
        .env(config.0, config.1)
        .current_dir(dir)
        .output()
        .await
        .unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

#[tokio::test]
async fn login_commands_follow_the_logged_out_marker() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ("CLAUDE_CONFIG_DIR", dir.path());
    let (_, out) = run(&["auth", "status"], dir.path(), cfg).await;
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["loggedIn"],
        true
    );

    std::fs::write(dir.path().join("fake-logged-out"), "").unwrap();
    let (_, out) = run(&["auth", "status"], dir.path(), cfg).await;
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["loggedIn"],
        false
    );
    let (code, _) = run(&["auth", "login"], dir.path(), cfg).await;
    assert_eq!(code, Some(0));
    let (_, out) = run(&["auth", "status"], dir.path(), cfg).await;
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["loggedIn"],
        true
    );

    let cfg = ("CODEX_HOME", dir.path());
    std::fs::write(dir.path().join("fake-logged-out"), "").unwrap();
    assert_eq!(run(&["login", "status"], dir.path(), cfg).await.0, Some(1));
    assert_eq!(run(&["login"], dir.path(), cfg).await.0, Some(0));
    assert_eq!(run(&["login", "status"], dir.path(), cfg).await.0, Some(0));
    assert!(
        run(&["--version"], dir.path(), cfg)
            .await
            .1
            .contains("fake")
    );
}
