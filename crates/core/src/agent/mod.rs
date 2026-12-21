//! Adapters for the official programs: Claude Code (`claude -p`, stream-json) and Codex
//! (`codex app-server`, JSON-RPC). The engine sees only what is defined here.
//!
//! # What the engine can rely on
//!
//! * `spawn` starts the process; nothing is sent until `Session::send`.
//! * `SessionStarted` arrives once per provider session id (Claude: at the first turn's init;
//!   Codex: right after the thread is started or resumed). It repeats only if the id changes.
//! * `send()` on an idle session starts one turn and yields exactly one `TurnEnded`.
//!   Messages sent before a Codex thread is ready wait for it and start in order.
//! * `send()` while a turn runs:
//!   - Codex: `turn/steer` joins the text into the running turn, so there is **no extra**
//!     `TurnEnded` for it. If the provider refuses the steer, the text starts a new turn right
//!     after the running one ends and that turn has its own `TurnEnded`.
//!   - Claude: the text is written to the process and folded into the running turn (checked
//!     against the real 2.1.353: the model answers both, one `result`, `queued_turn_count` 0),
//!     so it has **no** `TurnEnded` of its own, same as Codex. Every `result` ends a turn.
//!     After it the adapter expects as many more turns as Claude says are queued
//!     (`queued_turn_count`). A message written while that `result` was in flight is settled by
//!     `--replay-user-messages`: Claude echoes each of our messages (with our uuid) when it
//!     consumes it. An echo before the `result` means folded; one still missing means the
//!     message starts a new turn, which then gets its own `TurnEnded`. If echoes never arrive
//!     the adapter cannot hang: a `system/init` with no turn open (a turn it did not expect)
//!     opens one. The only imprecision left is that without echoes `TurnEnded` can come
//!     slightly before the engine learns another turn is starting; events of that turn follow.
//! * Before `TurnEnded`, every tool still without a result gets `ToolFinished(Failed)` and an
//!   open text block gets `TextEnd`. Pending permission requests are dropped (no event).
//! * A process that ends mid-turn yields `TurnEnded(Failed(reason))` then `Exited`. Exit while
//!   idle yields only `Exited`. `shutdown()` mid-turn yields `TurnEnded(Interrupted)` then
//!   `Exited`. `Exited` is always the last event; the channel closes after it. If the consumer
//!   is not draining when `shutdown()` runs, trailing events may be dropped; the channel still
//!   closes.
//! * The event channel is bounded and never blocks `send`, `answer`, `interrupt` or `shutdown`.
//!   While the consumer is slow the adapter stops reading the provider (back-pressure through
//!   the pipe) and merges adjacent `TextDelta`s. Dropping the receiver ends the session.
//! * `Limit` is sent at most once per turn; `LimitCleared` when the provider says the account is
//!   usable again after a `Limit`.
//! * Dropping the `Session` kills the whole process tree.

mod claude;
mod codex;
mod io;
mod probe;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod usage;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

pub use crate::accounts::{AgentEnv, Secret};
pub use probe::{Probe, probe};
pub use usage::usage;

use crate::error::{Error, Result};
use crate::model::{
    Activity, Millis, ModelInfo, PermissionDecision, Provider, RequestId, ToolCall, ToolStatus,
};

/// Capacity of the event channel returned by `spawn`.
pub const EVENT_CAPACITY: usize = 256;
const COMMAND_CAPACITY: usize = 64;
const KILL_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    Ask,
    AutoEdit,
    Sandboxed,
}

/// Direction of a raw line, for the engine's log of provider traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawDir {
    /// We wrote it to the provider.
    In,
    /// The provider's stdout.
    Out,
    /// The provider's stderr.
    Err,
}

/// Called for every raw line, already without the API key. Runs on the adapter's tasks:
/// hand the line to a bounded channel or a buffer and return quickly.
#[derive(Clone)]
pub struct RawSink(Arc<RawFn>);

type RawFn = dyn Fn(RawDir, &str) + Send + Sync;

impl RawSink {
    pub fn new(f: impl Fn(RawDir, &str) + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub(crate) fn line(&self, dir: RawDir, line: &str) {
        (self.0)(dir, line);
    }
}

impl std::fmt::Debug for RawSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RawSink")
    }
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub env: AgentEnv,
    pub model: String,
    pub effort: Option<String>,
    pub access: Access,
    /// Provider session id to continue.
    pub resume: Option<String>,
    /// Claude `--append-system-prompt`, Codex `developerInstructions`.
    pub append_system_prompt: Option<String>,
    pub raw_sink: Option<RawSink>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEnd {
    Completed,
    Interrupted,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    SessionStarted {
        session_id: String,
    },
    /// Text of the main agent only. Adjacent deltas may arrive merged.
    TextDelta(String),
    /// Closes the text block the deltas belonged to.
    TextEnd,
    ToolStarted(ToolCall),
    ToolFinished {
        id: String,
        status: ToolStatus,
        added: Option<u32>,
        removed: Option<u32>,
    },
    /// The user must answer with `Session::answer`.
    Permission {
        id: RequestId,
        activity: Activity,
        detail: String,
    },
    /// The provider withdrew a request before it was answered.
    PermissionCancelled {
        id: RequestId,
    },
    Limit {
        resets_at: Option<Millis>,
    },
    LimitCleared,
    TurnEnded(TurnEnd),
    Exited,
}

pub(crate) enum Cmd {
    Send(String, oneshot::Sender<Result<()>>),
    Answer(RequestId, PermissionDecision, oneshot::Sender<Result<()>>),
    Interrupt(oneshot::Sender<Result<()>>),
    Shutdown,
}

/// Handle to one running provider process. Dropping it kills the process tree.
#[derive(Debug)]
pub struct Session {
    provider: Provider,
    cmds: mpsc::Sender<Cmd>,
    task: JoinHandle<()>,
}

impl Session {
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// See the module docs for what happens when a turn is already running.
    pub async fn send(&self, text: impl Into<String>) -> Result<()> {
        let text = text.into();
        self.call(|reply| Cmd::Send(text, reply)).await
    }

    /// Answers a `Permission` event. Fails when the request is unknown or already settled.
    pub async fn answer(&self, id: &RequestId, decision: PermissionDecision) -> Result<()> {
        let id = id.clone();
        self.call(|reply| Cmd::Answer(id, decision, reply)).await
    }

    /// Asks the provider to stop the running turn; it ends with `TurnEnded(Interrupted)`.
    /// Does nothing when idle.
    pub async fn interrupt(&self) -> Result<()> {
        self.call(Cmd::Interrupt).await
    }

    /// Kills the process tree and waits for the adapter to finish.
    pub async fn shutdown(self) {
        let _ = self.cmds.send(Cmd::Shutdown).await;
        let mut this = self;
        let _ = (&mut this.task).await;
    }

    async fn call(&self, make: impl FnOnce(oneshot::Sender<Result<()>>) -> Cmd) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        let gone = || Error::Agent("session has ended".into());
        self.cmds.send(make(tx)).await.map_err(|_| gone())?;
        rx.await.map_err(|_| gone())?
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Aborting drops the adapter task, which owns the process tree and kills it.
        self.task.abort();
    }
}

/// Starts the provider process. Events arrive on the returned channel.
pub async fn spawn(
    provider: Provider,
    config: SessionConfig,
) -> Result<(Session, mpsc::Receiver<AgentEvent>)> {
    let host = io::Host::detect().await;
    let args = match provider {
        Provider::Claude => claude::args(&config, &host),
        Provider::Codex => codex::args(&config),
    };
    let child = io::launch(provider, &config.program, &args, &config.cwd, &config.env).await?;
    let (events_tx, events_rx) = mpsc::channel(EVENT_CAPACITY);
    let (cmds_tx, cmds_rx) = mpsc::channel(COMMAND_CAPACITY);
    let ctx = io::Ctx {
        env: config.env.clone(),
        sink: config.raw_sink.clone(),
        label: match provider {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        },
    };
    let task = match provider {
        Provider::Claude => {
            let proto = claude::Claude::new(&config);
            tokio::spawn(io::drive(proto, child, cmds_rx, events_tx, ctx))
        }
        Provider::Codex => {
            let proto = codex::Codex::new(&config);
            tokio::spawn(io::drive(proto, child, cmds_rx, events_tx, ctx))
        }
    };
    Ok((
        Session {
            provider,
            cmds: cmds_tx,
            task,
        },
        events_rx,
    ))
}

pub(crate) fn model_info(
    id: &str,
    name: &str,
    description: &str,
    efforts: Vec<String>,
    default_effort: Option<String>,
) -> ModelInfo {
    ModelInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        description: description.to_owned(),
        efforts,
        default_effort,
    }
}
