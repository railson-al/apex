//! Plumbing both providers share: starting the process, reading lines with a size cap, and the
//! task that owns one session. Protocol knowledge lives in claude.rs and codex.rs as state
//! machines (`Protocol`) that never touch IO, so they can be tested on recorded lines.

use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::{AgentEvent, Cmd, KILL_GRACE, RawDir, RawSink};
use crate::error::{Error, Result};
use crate::model::{PermissionDecision, Provider, RequestId};
use crate::platform::{ProcessTree, child_path, clean_env};

/// Longest provider line we keep. Longer ones are skipped with a warning.
pub(crate) const MAX_LINE: usize = 32 * 1024 * 1024;
/// Events held while the consumer is slow before we stop reading the provider.
const OUTBOX_CAP: usize = 1024;
const STDERR_LINES: usize = 20;
const STDERR_LINE_CHARS: usize = 300;
const STDERR_TAIL: usize = 5;

/// Facts about this machine that change the Claude sandbox settings.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host {
    pub restricts_userns: bool,
    pub var_run_is_link: bool,
}

impl Host {
    pub async fn detect() -> Self {
        tokio::task::spawn_blocking(|| Self {
            restricts_userns: crate::platform::restricts_user_namespaces(),
            var_run_is_link: std::fs::symlink_metadata("/var/run")
                .is_ok_and(|m| m.file_type().is_symlink()),
        })
        .await
        .unwrap_or(Self {
            restricts_userns: false,
            var_run_is_link: true,
        })
    }
}

pub(crate) struct Child {
    pub tree: ProcessTree,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// Clean env, then the account's variables, then the PATH the user's shell would have.
pub(crate) async fn launch(
    provider: Provider,
    program: &Path,
    args: &[String],
    cwd: &Path,
    env: &super::AgentEnv,
) -> Result<Child> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    clean_env(&mut cmd);
    for (k, v) in &env.vars {
        cmd.env(k, v);
    }
    if let (Provider::Claude, Some(key)) = (provider, &env.api_key) {
        cmd.env("ANTHROPIC_API_KEY", key.expose());
    }
    cmd.env("PATH", child_path().await);
    let mut tree = ProcessTree::spawn(&mut cmd)?;
    let pipe = |what: &str| Error::Agent(format!("no {what} pipe"));
    let stdin = tree.child.stdin.take().ok_or_else(|| pipe("stdin"))?;
    let stdout = tree.child.stdout.take().ok_or_else(|| pipe("stdout"))?;
    let stderr = tree.child.stderr.take().ok_or_else(|| pipe("stderr"))?;
    Ok(Child {
        tree,
        stdin,
        stdout,
        stderr,
    })
}

pub(crate) enum Line {
    Text(String),
    /// A line over the cap, dropped; its length so far.
    Skipped(usize),
}

pub(crate) struct LineReader<R> {
    reader: BufReader<R>,
    buf: Vec<u8>,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub fn new(r: R) -> Self {
        Self {
            reader: BufReader::with_capacity(64 * 1024, r),
            buf: Vec::new(),
        }
    }

    /// Next line without its newline. Memory stays under `cap` however long the line is.
    pub async fn next(&mut self, cap: usize) -> std::io::Result<Option<Line>> {
        self.buf.clear();
        let mut skipped = 0usize;
        loop {
            let chunk = self.reader.fill_buf().await?;
            if chunk.is_empty() {
                return Ok(match (skipped, self.buf.is_empty()) {
                    (0, true) => None,
                    (0, false) => Some(self.take()),
                    (n, _) => Some(Line::Skipped(n)),
                });
            }
            let (part, found) = match chunk.iter().position(|b| *b == b'\n') {
                Some(i) => (i, true),
                None => (chunk.len(), false),
            };
            if skipped > 0 || self.buf.len() + part > cap {
                skipped += self.buf.len() + part;
                self.buf.clear();
            } else {
                self.buf
                    .extend_from_slice(chunk.get(..part).unwrap_or_default());
            }
            self.reader.consume(part + usize::from(found));
            if found {
                return Ok(Some(if skipped > 0 {
                    Line::Skipped(skipped)
                } else {
                    self.take()
                }));
            }
        }
    }

    /// Everything left, as text (for short outputs such as `auth status`). Stops at 1 MB.
    pub async fn read_all(&mut self, out: &mut String) -> std::io::Result<()> {
        while let Some(line) = self.next(1024 * 1024).await? {
            if let Line::Text(t) = line {
                out.push_str(&t);
                out.push('\n');
            }
            if out.len() > 1024 * 1024 {
                break;
            }
        }
        Ok(())
    }

    fn take(&mut self) -> Line {
        let text = String::from_utf8_lossy(&self.buf).into_owned();
        self.buf.clear();
        Line::Text(text.trim_end_matches('\r').to_owned())
    }
}

/// Everything one protocol step produces: events for the engine, lines for the provider.
#[derive(Default)]
pub(crate) struct Out {
    pub events: Vec<AgentEvent>,
    pub writes: Vec<Value>,
}

impl Out {
    pub fn emit(&mut self, event: AgentEvent) {
        self.events.push(event);
    }

    pub fn write(&mut self, line: Value) {
        self.writes.push(line);
    }
}

pub(crate) enum Gone {
    /// The process ended by itself; the text says how.
    Exited(String),
    Shutdown,
}

/// One provider's wire protocol as a state machine.
pub(crate) trait Protocol: Send + 'static {
    fn start(&mut self, _out: &mut Out) {}
    fn line(&mut self, line: Value, out: &mut Out);
    fn send(&mut self, text: String, out: &mut Out);
    fn answer(&mut self, id: &RequestId, decision: PermissionDecision, out: &mut Out)
    -> Result<()>;
    fn interrupt(&mut self, out: &mut Out);
    /// Close whatever is open. Must end the open turn exactly once.
    fn gone(&mut self, why: Gone, out: &mut Out);
}

#[derive(Clone)]
pub(crate) struct Ctx {
    pub env: super::AgentEnv,
    pub sink: Option<RawSink>,
    pub label: &'static str,
}

impl Ctx {
    fn raw(&self, dir: RawDir, line: &str) {
        if let Some(sink) = &self.sink {
            sink.line(dir, line);
        }
    }
}

type Ring = Arc<Mutex<VecDeque<String>>>;

async fn read_stdout(stdout: ChildStdout, tx: mpsc::Sender<Line>, ctx: Ctx) {
    let mut reader = LineReader::new(stdout);
    loop {
        match reader.next(MAX_LINE).await {
            Ok(Some(Line::Text(text))) => {
                let text = ctx.env.redact(&text).into_owned();
                ctx.raw(RawDir::Out, &text);
                if tx.send(Line::Text(text)).await.is_err() {
                    return;
                }
            }
            Ok(Some(skipped)) => {
                if tx.send(skipped).await.is_err() {
                    return;
                }
            }
            Ok(None) | Err(_) => return,
        }
    }
}

async fn drain_stderr(stderr: ChildStderr, ring: Ring, ctx: Ctx) {
    let mut reader = LineReader::new(stderr);
    // Only the tail matters; the cap keeps a runaway line from filling memory.
    while let Ok(Some(line)) = reader.next(64 * 1024).await {
        let Line::Text(text) = line else { continue };
        let text = ctx.env.redact(&text).into_owned();
        ctx.raw(RawDir::Err, &text);
        let short: String = text.chars().take(STDERR_LINE_CHARS).collect();
        let mut lines = ring.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.len() == STDERR_LINES {
            lines.pop_front();
        }
        lines.push_back(short);
    }
}

fn push(outbox: &mut VecDeque<AgentEvent>, event: AgentEvent) {
    if let AgentEvent::TextDelta(more) = &event
        && let Some(AgentEvent::TextDelta(last)) = outbox.back_mut()
    {
        last.push_str(more);
        return;
    }
    outbox.push_back(event);
}

struct Driver {
    outbox: VecDeque<AgentEvent>,
    stdin: ChildStdin,
    ctx: Ctx,
}

impl Driver {
    async fn apply(&mut self, out: &mut Out) {
        for event in out.events.drain(..) {
            push(&mut self.outbox, event);
        }
        for line in out.writes.drain(..) {
            let text = line.to_string();
            self.ctx.raw(RawDir::In, &self.ctx.env.redact(&text));
            let io = async {
                self.stdin.write_all(text.as_bytes()).await?;
                self.stdin.write_all(b"\n").await?;
                self.stdin.flush().await
            };
            if let Err(e) = io.await {
                // The process is gone or closing; the exit path reports it.
                tracing::debug!(error = %e, "write to provider failed");
            }
        }
    }
}

/// Owns the process and drives the protocol until the process is gone, the consumer left, or
/// `Shutdown`. It never waits for the consumer: only the outbox does.
pub(crate) async fn drive<P: Protocol>(
    mut proto: P,
    child: Child,
    mut cmds: mpsc::Receiver<Cmd>,
    events: mpsc::Sender<AgentEvent>,
    ctx: Ctx,
) {
    let Child {
        mut tree,
        stdin,
        stdout,
        stderr,
    } = child;
    let ring: Ring = Ring::default();
    let mut tasks = JoinSet::new();
    let (line_tx, mut lines) = mpsc::channel::<Line>(64);
    tasks.spawn(read_stdout(stdout, line_tx, ctx.clone()));
    tasks.spawn(drain_stderr(stderr, ring.clone(), ctx.clone()));
    let mut d = Driver {
        outbox: VecDeque::new(),
        stdin,
        ctx,
    };
    let mut out = Out::default();
    proto.start(&mut out);
    d.apply(&mut out).await;

    let mut exit: Option<String> = None;
    let (mut eof, mut finalized, mut shutdown) = (false, false, false);
    loop {
        if !finalized
            && eof
            && let Some(status) = &exit
        {
            let tail = {
                let lines = ring.lock().unwrap_or_else(PoisonError::into_inner);
                let skip = lines.len().saturating_sub(STDERR_TAIL);
                lines
                    .iter()
                    .skip(skip)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            let mut reason = format!("{} exited ({status})", d.ctx.label);
            if !tail.is_empty() {
                reason.push_str(": ");
                reason.push_str(&tail);
            }
            proto.gone(Gone::Exited(reason), &mut out);
            out.emit(AgentEvent::Exited);
            d.apply(&mut out).await;
            finalized = true;
        }
        if finalized && d.outbox.is_empty() {
            break;
        }
        tokio::select! {
            biased;
            cmd = cmds.recv() => match cmd {
                None => break,
                Some(Cmd::Shutdown) => { shutdown = true; break; }
                Some(cmd) => {
                    handle(&mut proto, cmd, finalized, &mut out);
                    d.apply(&mut out).await;
                }
            },
            permit = events.reserve(), if !d.outbox.is_empty() => match permit {
                Ok(permit) => {
                    if let Some(event) = d.outbox.pop_front() {
                        permit.send(event);
                    }
                }
                Err(_) => break,
            },
            status = tree.wait(), if exit.is_none() => {
                exit = Some(status.map_or_else(|e| e.to_string(), |s| s.to_string()));
            },
            line = lines.recv(), if !eof && !finalized && d.outbox.len() < OUTBOX_CAP => match line {
                Some(Line::Text(text)) => match serde_json::from_str::<Value>(&text) {
                    Ok(value) => {
                        proto.line(value, &mut out);
                        d.apply(&mut out).await;
                    }
                    Err(_) => tracing::debug!(provider = d.ctx.label, "provider line is not JSON"),
                },
                Some(Line::Skipped(n)) => {
                    tracing::warn!(provider = d.ctx.label, bytes = n, "provider line over the size cap skipped");
                }
                None => eof = true,
            },
        }
    }
    if shutdown {
        let _ = tree.kill_tree(KILL_GRACE).await;
        if !finalized {
            proto.gone(Gone::Shutdown, &mut out);
            out.emit(AgentEvent::Exited);
            d.apply(&mut out).await;
        }
        // The consumer may not be draining: deliver what fits, never wait.
        while let Some(event) = d.outbox.pop_front() {
            if events.try_send(event).is_err() {
                break;
            }
        }
    }
    drop(tasks);
}

fn handle<P: Protocol>(proto: &mut P, cmd: Cmd, finalized: bool, out: &mut Out) {
    let ended = || Err(Error::Agent("session has ended".into()));
    match cmd {
        Cmd::Send(text, reply) => {
            let result = if finalized {
                ended()
            } else {
                proto.send(text, out);
                Ok(())
            };
            let _ = reply.send(result);
        }
        Cmd::Answer(id, decision, reply) => {
            let result = if finalized {
                ended()
            } else {
                proto.answer(&id, decision, out)
            };
            let _ = reply.send(result);
        }
        Cmd::Interrupt(reply) => {
            if !finalized {
                proto.interrupt(out);
            }
            let _ = reply.send(Ok(()));
        }
        Cmd::Shutdown => {}
    }
}

// ------------------------------------------------------------------ text helpers

/// `s` cut to `max` chars on a char boundary, first line only, with an ellipsis when cut.
pub(crate) fn short(s: &str, max: usize) -> String {
    let line = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    match line.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", line.get(..cut).unwrap_or(line).trim_end()),
        None if line.len() < s.trim().len() => format!("{line}…"),
        None => line.to_owned(),
    }
}

/// Path relative to the working directory when inside it.
pub(crate) fn rel(path: &str, cwd: &Path) -> String {
    Path::new(path)
        .strip_prefix(cwd)
        .map_or_else(|_| path.to_owned(), |p| p.display().to_string())
}

pub(crate) fn count_lines(s: &str) -> u32 {
    u32::try_from(s.lines().count()).unwrap_or(u32::MAX)
}

pub(crate) fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// `v[key] = val` for an object, without indexing.
pub(crate) fn set(v: &mut Value, key: &str, val: Value) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_owned(), val);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn long_lines_are_skipped_without_losing_the_next() {
        let data = format!("short\n{}\nafter\nlast", "x".repeat(5000));
        let mut r = LineReader::new(data.as_bytes());
        let mut seen = Vec::new();
        while let Some(line) = r.next(100).await.unwrap() {
            seen.push(match line {
                Line::Text(t) => t,
                Line::Skipped(n) => format!("skipped {n}"),
            });
        }
        assert_eq!(seen, ["short", "skipped 5000", "after", "last"]);
    }

    #[test]
    fn adjacent_text_deltas_merge_but_other_events_stay_apart() {
        let mut q = VecDeque::new();
        for e in [
            AgentEvent::TextDelta("a".into()),
            AgentEvent::TextDelta("b".into()),
            AgentEvent::TextEnd,
            AgentEvent::TextDelta("c".into()),
        ] {
            push(&mut q, e);
        }
        assert_eq!(q.len(), 3);
        assert_eq!(q.front(), Some(&AgentEvent::TextDelta("ab".into())));
    }
}
