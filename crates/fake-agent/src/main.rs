//! One binary that imitates both `claude` and `codex`, for tests with no network.
//!
//! Mode follows the arguments, like the real programs:
//!   claude -p --input-format stream-json ...   Claude Code stream-json (--resume <id>, --permission-mode <m>, --tools <list>)
//!   codex app-server                           Codex JSON-RPC over stdio
//!   claude auth status | auth login            login state (JSON `{"loggedIn":..., "email":..., "subscriptionType":...}`)
//!   codex login | login status                 login state (plain text, exit code 1 when logged out)
//!   claude update | codex update              the official updater, steered by files beside the program
//!                                              (the folder of argv[0], named `<program>.<file>`): `update-mode` is
//!                                              `current` (default), `upgrade` (writes `update-to`, default 9.9.9-fake,
//!                                              into `version`), `gate:<fifo>:<fifo>` (opens the first for writing, then
//!                                              reads the second to its end),
//!                                              `fail` (error on stderr, exit 1), `noisy` (colors and a flood
//!                                              before it fails) or `hang` / `hang:/path/fifo` (a grandchild
//!                                              that holds the fifo, then waits for ever)
//!   --version                                  prints the file `<program>.version` beside the program when there is one
//! Usage (`get_usage`, `account/rateLimits/read`): the file `fake-usage` in CLAUDE_CONFIG_DIR / CODEX_HOME
//! picks the answer: `error` (the program refuses), `old` (Codex: method not found), `none` (no limits),
//! or nothing for the recorded one.
//! Logged out means the file `fake-logged-out` exists in CLAUDE_CONFIG_DIR / CODEX_HOME;
//! the login commands delete it.
//!
//! The wire formats are copied from the recordings in crates/core/tests/fixtures.
//! Behaviour comes from directives written anywhere in the prompt, run in order:
//!   [[say:text]]                 agent says text
//!   [[stream:N]]                 one message of N text deltas
//!   [[write:path:content]]       write a file. Asks first when the mode requires it
//!                                (Claude: default permission mode; Codex: read-only sandbox
//!                                with an approval policy other than never). Blocked when the
//!                                tool is not allowed (Claude: --tools without Write; Codex:
//!                                read-only sandbox with policy never)
//!   [[ask:command]]              asks permission for a command (never runs it), then says
//!                                "ran: command" or "denied: command" by the answer
//!   [[ask-all:a|b|c]]            Claude: asks permission for all the commands at once, waits for every
//!                                answer, then says "ran: x" or "denied: x" for each, in order
//!                                (Codex: asks one after the other, like [[ask]])
//!   [[hang]]                     runs until interrupted
//!   [[deaf]]                     blocks without reading input: ignores interrupts too, only a kill ends it
//!   [[spawn-child]]              starts a grandchild `sleep 1000` and says "child pid N".
//!                                [[spawn-child:/path/fifo]] gives the grandchild that FIFO as
//!                                stdout instead of ours: the reader sees EOF when it is dead
//!   [[askuser]]                  the agent asks the user a question through the provider's
//!                                question tool, then says "askuser: allowed" or "askuser: denied"
//!   [[wait-fold]]                Claude: waits until a user message sent mid-turn arrives; it is
//!                                folded into the turn (answered before the one result), as in
//!                                the real program. Messages are echoed with
//!                                --replay-user-messages
//!   [[show-answer]]              says the last answer received to a request, as JSON
//!   [[stderr:text]]              writes text to stderr
//!   [[echo-env:NAME]]            says "NAME=value"
//!   [[limit]] [[limit:EPOCH_S]]  usage limit reached, with reset time (default: in one hour)
//!   [[crash]]                    exits at once with code 3
//!   [[unknown-event]]            sends events of types no client knows
//!   [[only:text]]                what follows (up to the next gate) runs only when the prompt, without
//!                                its directives, contains text; [[only:]] runs it always
//!   [[once:path]]                what follows (inside an open gate) runs only the first time anyone
//!                                reaches this path (the file is created)
//!   [[next:text]]                the next prompt with no directives of its own is answered with
//!                                text instead of "Done." (several accumulate, in order)
//!   [[show-prompt]]              says the whole prompt it got, as "prompt: <text>"
//!   [[env]]                      says a JSON object: configDir, apiKeysSet (booleans), args, cwd, path,
//!                                plus what the protocol was told (Codex: policy, model, instructions)
//! A prompt without directives is answered with "Done.".
//! Several turns, interrupt (Claude: control_request interrupt; Codex: turn/interrupt) and
//! resume (--resume <id>; thread/resume) work as in the real programs.

// Test double: it indexes serde_json values of recorded fixtures, where a missing key
// gives null instead of failing. Nothing here runs in the app.
#![allow(clippy::indexing_slicing)]

mod claude;
mod codex;

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

const FIXTURE_CLAUDE: &str =
    include_str!("../../core/tests/fixtures/claude_write_with_permission.jsonl");
const FIXTURE_CODEX: &str =
    include_str!("../../core/tests/fixtures/codex_write_with_approval.jsonl");
const FIXTURE_USAGE: &str = include_str!("../../core/tests/fixtures/claude_get_usage.json");
pub(crate) const LOGGED_OUT_FILE: &str = "fake-logged-out";
/// What the fake says about who is logged in. Never a real address.
pub(crate) const FAKE_EMAIL: &str = "fake.user@example.com";
pub(crate) const FAKE_PLAN: &str = "pro";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    /// The turn already ended (interrupted or limit reached).
    Stop,
}

/// What a message that arrives in the middle of a turn means.
pub enum Event {
    Interrupt,
    /// Answer to a request the agent sent: its id and the body.
    Answer(Value, Value),
    Other,
}

enum Directive {
    Say(String),
    Stream(usize),
    Write(String, String),
    Ask(String),
    AskAll(Vec<String>),
    Hang,
    Deaf,
    SpawnChild(Option<String>),
    AskUser,
    ShowAnswer,
    WaitFold,
    Stderr(String),
    EchoEnv(String),
    Limit(Option<i64>),
    Crash,
    UnknownEvent,
    Env,
    ShowPrompt,
}

/// What a prompt says without its directives: what `[[only:...]]` looks at.
fn plain_text(prompt: &str) -> String {
    let mut out = String::new();
    let mut rest = prompt;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        match after.split_once("]]") {
            Some((_, tail)) => rest = tail,
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Answers kept for later prompts that carry no directive of their own (`[[next:text]]`).
static NEXT: std::sync::Mutex<VecDeque<String>> = std::sync::Mutex::new(VecDeque::new());

fn next_answer() -> Option<String> {
    NEXT.lock().ok()?.pop_front()
}

fn directives(prompt: &str) -> Vec<Directive> {
    let plain = plain_text(prompt);
    // Gates: `[[only:text]]` runs what follows only when the prompt contains `text`
    // (empty text: always); `[[once:path]]` only the first time, tracked by creating `path`.
    let mut active = true;
    let mut out = Vec::new();
    let mut rest = prompt;
    while let Some((_, after)) = rest.split_once("[[") {
        let Some((inner, tail)) = after.split_once("]]") else {
            break;
        };
        rest = tail;
        let (name, arg) = inner.split_once(':').unwrap_or((inner, ""));
        match name {
            "only" => {
                active = arg.is_empty() || plain.contains(arg);
                continue;
            }
            "once" => {
                // Inside a closed gate it is not reached, so the file is not created.
                active = active
                    && (arg.is_empty()
                        || std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(arg)
                            .is_ok());
                continue;
            }
            _ if !active => continue,
            "next" => {
                if let Ok(mut queue) = NEXT.lock() {
                    queue.push_back(arg.to_owned());
                }
                continue;
            }
            _ => {}
        }
        out.extend(match name {
            "say" => Some(Directive::Say(arg.into())),
            "stream" => Some(Directive::Stream(arg.parse().unwrap_or(1))),
            "write" => arg
                .split_once(':')
                .map(|(p, c)| Directive::Write(p.into(), c.into())),
            "ask" => Some(Directive::Ask(arg.into())),
            "ask-all" => Some(Directive::AskAll(
                arg.split('|').map(str::to_owned).collect(),
            )),
            "hang" => Some(Directive::Hang),
            "deaf" => Some(Directive::Deaf),
            "spawn-child" => Some(Directive::SpawnChild(
                (!arg.is_empty()).then(|| arg.to_owned()),
            )),
            "askuser" => Some(Directive::AskUser),
            "wait-fold" => Some(Directive::WaitFold),
            "show-answer" => Some(Directive::ShowAnswer),
            "stderr" => Some(Directive::Stderr(arg.into())),
            "echo-env" => Some(Directive::EchoEnv(arg.into())),
            "limit" => Some(Directive::Limit(arg.parse().ok())),
            "crash" => Some(Directive::Crash),
            "unknown-event" => Some(Directive::UnknownEvent),
            "env" => Some(Directive::Env),
            "show-prompt" => Some(Directive::ShowPrompt),
            _ => None,
        });
    }
    out
}

/// The part of the agent the directives need. Each protocol implements it.
pub(crate) trait Agent {
    async fn say(&mut self, text: &str);
    async fn stream(&mut self, deltas: usize) -> Flow;
    async fn write(&mut self, path: &str, content: &str) -> Flow;
    async fn ask(&mut self, command: &str) -> Flow;
    /// Asks about every command before waiting for any answer, when the protocol allows it.
    async fn ask_all(&mut self, commands: &[String]) -> Flow {
        for command in commands {
            if self.ask(command).await == Flow::Stop {
                return Flow::Stop;
            }
        }
        Flow::Continue
    }
    async fn hang(&mut self) -> Flow;
    async fn ask_user(&mut self) -> Flow;
    /// Claude: wait until a message sent mid-turn has been folded in. Codex: nothing.
    async fn wait_fold(&mut self) -> Flow {
        Flow::Continue
    }
    /// The last answer the client gave to one of our requests.
    fn last_answer(&self) -> Value;
    /// Protocol-specific parts of the `[[env]]` report.
    fn extras(&self) -> Value {
        Value::Null
    }
    async fn limit(&mut self, resets_at: i64) -> Flow;
    fn unknown_event(&mut self);
    /// An interrupt that arrived between two steps.
    fn interrupt_pending(&mut self) -> bool;
    async fn interrupted(&mut self);
}

pub(crate) async fn run(agent: &mut impl Agent, prompt: &str) -> Flow {
    let steps = directives(prompt);
    if steps.is_empty() {
        let answer = next_answer().unwrap_or_else(|| "Done.".into());
        agent.say(&answer).await;
    }
    for step in steps {
        if agent.interrupt_pending() {
            agent.interrupted().await;
            return Flow::Stop;
        }
        let flow = match step {
            Directive::Say(text) => {
                agent.say(&text).await;
                Flow::Continue
            }
            Directive::Stream(n) => agent.stream(n).await,
            Directive::Write(path, content) => agent.write(&path, &content).await,
            Directive::Ask(command) => agent.ask(&command).await,
            Directive::AskAll(commands) => agent.ask_all(&commands).await,
            Directive::Hang => agent.hang().await,
            // Never reads its input again: neither an interrupt nor a close reaches it.
            Directive::Deaf => std::future::pending().await,
            Directive::AskUser => agent.ask_user().await,
            Directive::WaitFold => agent.wait_fold().await,
            Directive::ShowAnswer => {
                let text = agent.last_answer().to_string();
                agent.say(&text).await;
                Flow::Continue
            }
            Directive::Stderr(text) => {
                eprintln!("{text}");
                Flow::Continue
            }
            Directive::EchoEnv(name) => {
                let value = std::env::var(&name).unwrap_or_default();
                agent.say(&format!("{name}={value}")).await;
                Flow::Continue
            }
            Directive::SpawnChild(fifo) => {
                let text = match spawn_child(fifo.as_deref()) {
                    Some(pid) => format!("child pid {pid}"),
                    None => "child failed".into(),
                };
                agent.say(&text).await;
                Flow::Continue
            }
            Directive::Limit(at) => {
                agent
                    .limit(at.unwrap_or_else(|| now_ms() / 1000 + 3600))
                    .await
            }
            Directive::Crash => std::process::exit(3),
            Directive::UnknownEvent => {
                agent.unknown_event();
                Flow::Continue
            }
            Directive::ShowPrompt => {
                agent.say(&format!("prompt: {prompt}")).await;
                Flow::Continue
            }
            Directive::Env => {
                let mut report = env_report();
                if let (Some(base), Some(more)) =
                    (report.as_object_mut(), agent.extras().as_object())
                {
                    base.extend(more.clone());
                }
                agent.say(&report.to_string()).await;
                Flow::Continue
            }
        };
        if flow == Flow::Stop {
            return Flow::Stop;
        }
    }
    Flow::Continue
}

/// A grandchild in our process group that keeps our stdout open, like a real tool process.
fn spawn_child(fifo: Option<&str>) -> Option<u32> {
    let mut cmd = std::process::Command::new("sleep");
    cmd.arg("1000").stdin(std::process::Stdio::null());
    if let Some(path) = fifo {
        // Blocks until the test opens the read end.
        let out = std::fs::OpenOptions::new().write(true).open(path).ok()?;
        cmd.stdout(out);
    }
    let child = cmd.spawn().ok()?;
    Some(child.id())
}

fn env_report() -> Value {
    let set = |name: &str| std::env::var_os(name).is_some();
    let var = |name: &str| std::env::var(name).ok();
    let keys = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "CLAUDECODE",
    ];
    json!({
        "configDir": var("CLAUDE_CONFIG_DIR").or_else(|| var("CODEX_HOME")),
        "apiKeysSet": keys.iter().map(|k| ((*k).to_owned(), json!(set(k)))).collect::<serde_json::Map<_, _>>(),
        "args": std::env::args().skip(1).collect::<Vec<_>>(),
        "cwd": std::env::current_dir().ok(),
        "path": var("PATH"),
    })
}

/// One JSON line on stdout. A closed pipe means the client is gone.
pub fn emit(value: &Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{value}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn write_file(path: &str, content: &str) -> std::io::Result<()> {
    if let Some(dir) = Path::new(path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content)
}

/// Looks up a recorded response by request id, to copy its exact shape.
pub fn fixture(file: &str, matches: impl Fn(&Value) -> bool) -> Value {
    file.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| matches(v))
        .unwrap_or(Value::Null)
}

/// Client messages, parsed. Lines that are not JSON are ignored.
pub struct Input {
    rx: mpsc::Receiver<Value>,
    queued: VecDeque<Value>,
}

impl Input {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            let mut lines = BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(value) = serde_json::from_str(&line)
                    && tx.send(value).await.is_err()
                {
                    break;
                }
            }
        });
        Self {
            rx,
            queued: VecDeque::new(),
        }
    }

    /// The next message for the main loop: what arrived during a turn first.
    /// None when the client closed stdin.
    pub async fn next(&mut self) -> Option<Value> {
        match self.queued.pop_front() {
            Some(v) => Some(v),
            None => self.rx.recv().await,
        }
    }

    /// Keeps a message that came in during a turn for the main loop.
    pub fn queue(&mut self, message: Value) {
        self.queued.push_back(message);
    }

    /// A message during a turn. Stdin closing ends the program, as it would the real one.
    pub async fn recv(&mut self) -> Value {
        match self.rx.recv().await {
            Some(v) => v,
            None => std::process::exit(0),
        }
    }

    pub fn queued_len(&self) -> usize {
        self.queued.len()
    }

    pub fn try_next(&mut self) -> Option<Value> {
        self.rx.try_recv().ok()
    }
}

/// Where the control file `name` of this program is: `<program>.<name>` in its folder.
/// `claude` and `codex` are links to this binary in one folder, so each has its own.
fn beside_path(name: &str) -> Option<std::path::PathBuf> {
    let me = std::env::args().next()?;
    let me = Path::new(&me);
    let file = me.file_name()?.to_string_lossy();
    Some(me.parent()?.join(format!("{file}.{name}")))
}

fn beside_program(name: &str) -> Option<String> {
    std::fs::read_to_string(beside_path(name)?).ok()
}

/// The official updater. See the top of the file for what steers it.
fn update() {
    let mode = beside_program("update-mode").unwrap_or_default();
    let (mode, arg) = mode.trim().split_once(':').unwrap_or((mode.trim(), ""));
    match mode {
        "upgrade" => {
            let to = beside_program("update-to").unwrap_or_else(|| "9.9.9-fake".into());
            if let Some(path) = beside_path("version") {
                let _ = std::fs::write(path, to.trim());
            }
            println!("Updated to {}", to.trim());
        }
        "fail" => {
            eprintln!("Checking for updates...");
            eprintln!("error: could not reach https://user:hunter2@updates.example.invalid/latest");
            std::process::exit(1);
        }
        "noisy" => {
            for i in 0..20_000 {
                println!("progress {i} of a very long download that keeps on printing");
            }
            eprintln!("\u{1b}[31merror:\u{1b}[0m disk is full");
            std::process::exit(1);
        }
        "hang" => {
            spawn_child((!arg.is_empty()).then_some(arg));
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1000));
            }
        }
        "gate" => {
            // Tells the test it started (the open returns when the test reads the first
            // FIFO), then waits for the test to write to and close the second one.
            let (started, release) = arg.split_once(':').unwrap_or_default();
            drop(std::fs::OpenOptions::new().write(true).open(started));
            let _ = std::fs::read(release);
            println!("Already up to date");
        }
        _ => println!("Already up to date"),
    }
}

/// What `fake-usage` says in the config folder of the account.
fn usage_mode(var: &str) -> String {
    config_dir(var)
        .and_then(|d| std::fs::read_to_string(d.join("fake-usage")).ok())
        .map(|m| m.trim().to_owned())
        .unwrap_or_default()
}

fn config_dir(var: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(var).map(Into::into)
}

fn logged_in(var: &str) -> bool {
    config_dir(var).is_none_or(|d| !d.join(LOGGED_OUT_FILE).exists())
}

fn log_in(var: &str) {
    if let Some(dir) = config_dir(var) {
        let _ = std::fs::remove_file(dir.join(LOGGED_OUT_FILE));
    }
}

fn arg_after(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let called_codex = std::env::args().next().is_some_and(|a| a.contains("codex"));
    match words.as_slice() {
        ["--version"] => match beside_program("version") {
            Some(version) => println!("{}", version.trim()),
            None if called_codex => println!("codex-cli 0.0.0-fake"),
            None => println!("0.0.0-fake (Claude Code)"),
        },
        ["update"] => update(),
        ["auth", "status", ..] => {
            let ok = logged_in("CLAUDE_CONFIG_DIR");
            println!(
                "{}",
                json!({"loggedIn": ok, "authMethod": ok.then_some("claude.ai"), "apiProvider": "firstParty",
                    "email": ok.then_some(FAKE_EMAIL), "subscriptionType": ok.then_some(FAKE_PLAN),
                    "planTier": ok.then_some(FAKE_PLAN)})
            );
        }
        ["auth", "login", ..] | ["login"] => {
            log_in(if words.first() == Some(&"auth") {
                "CLAUDE_CONFIG_DIR"
            } else {
                "CODEX_HOME"
            });
            println!("Open this URL to sign in: https://example.invalid/login");
        }
        ["login", "status"] => {
            if logged_in("CODEX_HOME") {
                println!("Logged in using ChatGPT");
            } else {
                println!("Not logged in");
                std::process::exit(1);
            }
        }
        ["app-server", ..] => codex::serve(Input::start()).await,
        _ if words.contains(&"-p") || words.contains(&"--print") => {
            claude::serve(Input::start(), &args).await
        }
        _ => {
            eprintln!("fake-agent: unknown arguments {args:?}");
            std::process::exit(2);
        }
    }
    std::process::exit(0);
}
