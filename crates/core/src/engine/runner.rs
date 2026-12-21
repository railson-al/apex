//! One provider process and the turns it runs.
//!
//! `drive_turn` consumes the adapter's events for one turn: text goes to SQLite and out in
//! batches of at most one `TextDelta` per 100 ms per thread, consecutive tool calls share one
//! `Tools` item whose updates are batched the same way, notes change at most ten times a
//! second, and permission requests become items the user can answer (or, in a thread with
//! full access, are answered by the core, see `autoallow`). Raw provider lines go
//! to the thread's compressed log through a bounded channel and are flushed at turn end.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until, timeout};

use super::autoallow;
use super::scheduler::{Class, SlotGuard};
use super::{Inner, now_ms};
use crate::agent::{self, Access, AgentEvent, RawDir, RawSink, Session, SessionConfig, TurnEnd};
use crate::error::{Error, Result};
use crate::model::*;
use crate::store::RawLog;

/// Text and note updates leave at most this often per thread.
pub(crate) const BATCH: Duration = Duration::from_millis(100);
/// After a stop request the turn has this long to end by itself.
const STOP_GRACE: Duration = Duration::from_secs(2);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
const RAW_QUEUE: usize = 1024;
/// More than this of one message is kept in memory for parsing; the database has it all.
const MAX_MESSAGE: usize = 1024 * 1024;

pub(crate) enum RunCmd {
    /// The user wrote something.
    Send(String),
    Answer(RequestId, PermissionDecision, oneshot::Sender<Result<()>>),
    /// Interrupt, close the session and end the run.
    Stop,
    /// End the run now (shutdown, delete); nothing is written about it.
    Close,
}

/// What a drained command queue says about the run itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Halt {
    /// The user asked to stop.
    Stop,
    /// The run must end now.
    Close,
}

pub(crate) struct Ctx {
    pub inner: Arc<Inner>,
    pub tid: ThreadId,
    pub cmds: mpsc::Receiver<RunCmd>,
    pub raw_rx: mpsc::Receiver<(RawDir, String)>,
    raw_tx: mpsc::Sender<(RawDir, String)>,
    rawlog: Option<RawLog>,
    /// Messages the user sent while no turn was running.
    pub queued: Vec<String>,
    /// Earliest moment the next `TextDelta` may go out.
    next_flush: Instant,
}

impl Ctx {
    pub fn new(inner: Arc<Inner>, tid: ThreadId, cmds: mpsc::Receiver<RunCmd>) -> Self {
        let (raw_tx, raw_rx) = mpsc::channel(RAW_QUEUE);
        Self {
            inner,
            tid,
            cmds,
            raw_rx,
            raw_tx,
            rawlog: None,
            queued: Vec::new(),
            next_flush: Instant::now(),
        }
    }

    /// What the user wrote while waiting, as one message.
    pub fn take_queued(&mut self) -> Option<String> {
        if self.queued.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.queued).join("\n\n"))
        }
    }

    /// Takes every command that is waiting, without waiting for more: messages go to
    /// `queued`, answers for a session that is not running are refused, and a stop or close
    /// is reported (close wins).
    pub fn drain_cmds(&mut self) -> Option<Halt> {
        let mut halt = None;
        loop {
            match self.cmds.try_recv() {
                Ok(RunCmd::Send(text)) => self.queued.push(text),
                Ok(RunCmd::Answer(_, _, reply)) => {
                    let _ = reply.send(Err(Error::NotFound("permission request")));
                }
                Ok(RunCmd::Stop) => halt = halt.or(Some(Halt::Stop)),
                Ok(RunCmd::Close) => halt = Some(Halt::Close),
                Err(mpsc::error::TryRecvError::Empty) => return halt,
                Err(mpsc::error::TryRecvError::Disconnected) => return Some(Halt::Close),
            }
        }
    }

    pub async fn log_line(&mut self, dir: RawDir, line: &str) {
        let Some(log) = self.rawlog.as_mut() else {
            return;
        };
        let tag = match dir {
            RawDir::In => "in",
            RawDir::Out => "out",
            RawDir::Err => "err",
        };
        if let Err(e) = log.append(&format!("{tag} {line}")).await {
            tracing::warn!(error = %e, "raw log write failed");
        }
    }

    pub async fn flush_log(&mut self) {
        while let Ok((dir, line)) = self.raw_rx.try_recv() {
            self.log_line(dir, &line).await;
        }
        if let Some(log) = self.rawlog.as_mut()
            && let Err(e) = log.flush().await
        {
            tracing::warn!(error = %e, "raw log flush failed");
        }
    }
}

/// A provider process of this run.
pub(crate) struct Live {
    pub session: Session,
    pub rx: mpsc::Receiver<AgentEvent>,
    pub sel: Selection,
    pub access: Access,
}

impl Live {
    /// Kills the process tree (the adapter does, on shutdown or on drop).
    pub async fn close(self) {
        let Self { session, rx, .. } = self;
        let _ = timeout(SHUTDOWN_GRACE, session.shutdown()).await;
        drop(rx);
    }
}

#[derive(Debug)]
pub(crate) enum Turn {
    Completed,
    /// The provider ended the turn on its own account.
    Interrupted,
    Failed(String),
    Limit,
    /// The user asked to stop.
    Stopped,
    /// Nobody answered a permission request in time.
    PermissionTimeout,
    /// The run must end now.
    Closed,
}

pub(crate) struct TurnReport {
    pub end: Turn,
    /// The last agent message of the turn.
    pub text: String,
    pub last: Option<Item>,
}

impl Inner {
    /// The program for `claude`, `codex`, `git` or `gh`: the user's path, else a search.
    pub async fn program(&self, name: &str) -> Result<PathBuf> {
        let over = self.st().settings.program_paths.get(name).cloned();
        crate::platform::find_program(name, over.as_deref()).await
    }

    pub fn account(&self, id: &AccountId) -> Option<Account> {
        self.st().accounts.get(id).cloned()
    }

    /// Remembers the provider's session id: it must survive a crash to be resumed.
    pub async fn record_session(
        &self,
        tid: &ThreadId,
        stage: Option<AgentStage>,
        account: &AccountId,
        session_id: &str,
    ) -> Result<()> {
        self.mutate_internal(tid, |i| {
            let rec = match stage {
                Some(s) => {
                    i.resumable = Some(s);
                    i.stages.entry(s).or_default()
                }
                None => &mut i.chat,
            };
            rec.session_id = Some(session_id.to_owned());
            rec.account = Some(account.clone());
        });
        self.save_internal(tid).await
    }

    async fn emit_delta(&self, tid: &ThreadId, item: &ItemId, text: &str) -> Result<()> {
        let Some(journal) = self.journal(tid) else {
            return Ok(());
        };
        let _order = journal.lock().await;
        self.store.append_text(item, text).await?;
        self.emit(Event::TextDelta {
            thread_id: tid.clone(),
            item_id: item.clone(),
            text: text.to_owned(),
        });
        Ok(())
    }
}

/// Starts the provider process for a run. Its raw lines go to the thread's log.
pub(crate) async fn start_session(
    cx: &mut Ctx,
    stage: Option<AgentStage>,
    sel: &Selection,
    access: Access,
    cwd: PathBuf,
    resume: Option<String>,
) -> Result<Live> {
    let inner = &cx.inner;
    let account = inner
        .account(&sel.account_id)
        .ok_or(Error::NotFound("account"))?;
    let program = inner
        .program(match account.provider {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        })
        .await?;
    let mut env = inner.accounts.env(&sel.account_id).await?;
    // The board's agents never push. Codex gives its commands an environment of its own, so
    // its adapter hands these over as settings and nothing inherited may be counted.
    if access == Access::Sandboxed {
        let count = match account.provider {
            Provider::Claude => autoallow::inherited_config_count(&env.vars),
            Provider::Codex => 0,
        };
        env.vars.extend(autoallow::git_push_guard(count));
    }
    if cx.rawlog.is_none() {
        let mut log = inner.store.raw_log(&cx.tid).await?;
        if let Some(key) = &env.api_key {
            log = log.redact(key.expose());
        }
        cx.rawlog = Some(log);
    }
    let tx = cx.raw_tx.clone();
    let sink = RawSink::new(move |dir, line| {
        // A full queue drops the line: the log is a courtesy, the conversation is not.
        let _ = tx.try_send((dir, line.to_owned()));
    });
    let config = SessionConfig {
        program,
        cwd,
        env,
        model: sel.model.clone(),
        effort: sel.effort.clone(),
        access,
        resume,
        append_system_prompt: None,
        raw_sink: Some(sink),
    };
    let (session, rx) = agent::spawn(account.provider, config).await?;
    let tid = cx.tid.clone();
    inner.store.set_running(&tid, true).await?;
    {
        let mut st = inner.st();
        if let Some(run) = st.threads.get_mut(&tid).and_then(|rt| rt.run.as_mut()) {
            run.account = Some(sel.account_id.clone());
        }
    }
    let _ = stage;
    Ok(Live {
        session,
        rx,
        sel: sel.clone(),
        access,
    })
}

// ----------------------------------------------------------------------- sink

struct ToolsOpen {
    item: Item,
    calls: Vec<ToolCall>,
}

struct Sink {
    tid: ThreadId,
    stage: Option<AgentStage>,
    account: AccountId,
    /// Text is arriving for `last` (no `TextEnd` yet).
    text_open: bool,
    /// The newest agent message of the turn, with its whole text.
    last: Option<(Item, String)>,
    /// Text of `last` not yet saved and sent.
    pending: String,
    tools: Option<ToolsOpen>,
    tools_dirty: bool,
    note_dirty: bool,
    /// Requests waiting for an answer: their items.
    perms: Vec<(RequestId, Item)>,
    perm_at: Option<Instant>,
    limit: Option<Option<Millis>>,
    stopping: bool,
}

impl Sink {
    fn dirty(&self) -> bool {
        !self.pending.is_empty() || self.tools_dirty || self.note_dirty
    }

    /// Saves and sends what is waiting. With `wait`, sleeps until the rate limit allows it.
    async fn flush(&mut self, cx: &mut Ctx, wait: bool) -> Result<()> {
        if !self.dirty() {
            return Ok(());
        }
        if wait {
            sleep_until(cx.next_flush).await;
        } else if Instant::now() < cx.next_flush {
            return Ok(());
        }
        if !self.pending.is_empty()
            && let Some((item, _)) = &self.last
        {
            let text = std::mem::take(&mut self.pending);
            cx.inner.emit_delta(&self.tid, &item.id, &text).await?;
        }
        if self.tools_dirty {
            self.tools_dirty = false;
            if let Some(open) = &self.tools {
                let mut item = open.item.clone();
                item.body = ItemBody::Tools {
                    calls: open.calls.clone(),
                };
                cx.inner.replace_item(&item).await?;
            }
        }
        if self.note_dirty {
            self.note_dirty = false;
            cx.inner.save(&self.tid).await?;
        }
        cx.next_flush = Instant::now() + BATCH;
        Ok(())
    }

    fn set_note(&mut self, cx: &Ctx, note: Note) {
        let changed = cx
            .inner
            .mutate(&self.tid, |t| {
                let changed = t.note != note || t.status != Status::Running;
                t.note = note;
                t.status = Status::Running;
                changed
            })
            .unwrap_or(false);
        self.note_dirty |= changed;
    }

    async fn on_text(&mut self, cx: &mut Ctx, delta: String) -> Result<()> {
        if self.tools.is_some() {
            self.flush(cx, true).await?;
            self.tools = None;
        }
        if !self.text_open {
            // A new message: the old one's last words go out first.
            self.flush(cx, true).await?;
            let item = cx
                .inner
                .add_item(
                    &self.tid,
                    ItemBody::Agent {
                        text: delta.clone(),
                    },
                )
                .await?;
            self.last = Some((item, delta));
            self.text_open = true;
            self.set_note(cx, Note::Working { activity: None });
            return Ok(());
        }
        if let Some((_, full)) = self.last.as_mut()
            && full.len() < MAX_MESSAGE
        {
            full.push_str(&delta);
        }
        self.pending.push_str(&delta);
        if matches!(
            cx.inner.thread(&self.tid).map(|t| t.note),
            Some(Note::Working { activity: Some(_) })
        ) {
            self.set_note(cx, Note::Working { activity: None });
        }
        self.flush(cx, false).await
    }

    async fn on_tool_started(&mut self, cx: &mut Ctx, call: ToolCall) -> Result<()> {
        self.text_open = false;
        let activity = call.activity.clone();
        match self.tools.as_mut() {
            Some(open) => {
                open.calls.push(call);
                self.tools_dirty = true;
            }
            None => {
                self.flush(cx, true).await?;
                let item = cx
                    .inner
                    .add_item(
                        &self.tid,
                        ItemBody::Tools {
                            calls: vec![call.clone()],
                        },
                    )
                    .await?;
                self.tools = Some(ToolsOpen {
                    item,
                    calls: vec![call],
                });
            }
        }
        self.set_note(
            cx,
            Note::Working {
                activity: Some(activity),
            },
        );
        self.flush(cx, false).await
    }

    fn on_tool_finished(
        &mut self,
        id: &str,
        status: ToolStatus,
        added: Option<u32>,
        removed: Option<u32>,
    ) {
        if let Some(call) = self
            .tools
            .as_mut()
            .and_then(|o| o.calls.iter_mut().find(|c| c.id == id))
        {
            call.status = status;
            call.added = added;
            call.removed = removed;
            self.tools_dirty = true;
        }
    }

    async fn on_permission(
        &mut self,
        cx: &mut Ctx,
        live: &Live,
        id: RequestId,
        activity: Activity,
        detail: String,
    ) -> Result<()> {
        // Answered by the core: nothing is added to the conversation (the tool card already
        // shows what runs) and the thread never looks like it waits for the user. If the
        // answer cannot be delivered the user is asked after all.
        if self.allow_by_core(cx, live, &id, &activity, &detail).await {
            return Ok(());
        }
        self.text_open = false;
        self.tools = None;
        self.flush(cx, true).await?;
        cx.inner.mutate(&self.tid, |t| {
            t.status = Status::NeedsYou;
            t.note = Note::WaitingPermission;
        });
        self.note_dirty = false;
        let item = cx
            .inner
            .add_item(
                &self.tid,
                ItemBody::Permission {
                    request: PermissionRequest {
                        id: id.clone(),
                        activity: activity.clone(),
                        detail: detail.clone(),
                        decision: None,
                    },
                },
            )
            .await?;
        self.perms.push((id.clone(), item));
        self.perm_at
            .get_or_insert_with(|| Instant::now() + cx.inner.opts.permission_timeout);
        // Full access may have been given while the item was being saved: the switch looks
        // for waiting requests in the store and would have missed this one.
        if self.allow_by_core(cx, live, &id, &activity, &detail).await {
            self.settle(cx, &id, PermissionDecision::Allow).await;
        }
        Ok(())
    }

    /// Answers the request with Allow when the thread has full access and the request is
    /// one the core may allow. Whether the answer was delivered.
    async fn allow_by_core(
        &self,
        cx: &Ctx,
        live: &Live,
        id: &RequestId,
        activity: &Activity,
        detail: &str,
    ) -> bool {
        let permission = cx.inner.thread(&self.tid).map(|t| t.permission);
        permission.is_some_and(|p| autoallow::may_auto_allow(p, live.access, activity, detail))
            && live
                .session
                .answer(id, PermissionDecision::Allow)
                .await
                .is_ok()
    }

    /// Settles a request's item with the user's decision.
    async fn settle(&mut self, cx: &mut Ctx, id: &RequestId, decision: PermissionDecision) {
        let Some(pos) = self.perms.iter().position(|(r, _)| r == id) else {
            return;
        };
        let (_, mut item) = self.perms.remove(pos);
        if let ItemBody::Permission { request } = &mut item.body {
            request.decision = Some(decision);
        }
        if let Err(e) = cx.inner.replace_item(&item).await {
            tracing::warn!(error = %e, "could not save a permission answer");
        }
        if self.perms.is_empty() {
            self.perm_at = None;
            self.set_note(cx, Note::Working { activity: None });
        }
    }

    async fn answer(
        &mut self,
        cx: &mut Ctx,
        live: &Live,
        id: &RequestId,
        decision: PermissionDecision,
    ) -> Result<()> {
        if !self.perms.iter().any(|(r, _)| r == id) {
            return Err(Error::NotFound("permission request"));
        }
        live.session.answer(id, decision).await?;
        self.settle(cx, id, decision).await;
        Ok(())
    }

    async fn on_event(
        &mut self,
        cx: &mut Ctx,
        live: &Live,
        event: AgentEvent,
    ) -> Result<Option<Turn>> {
        match event {
            AgentEvent::SessionStarted { session_id } => {
                cx.inner
                    .record_session(&self.tid, self.stage, &self.account, &session_id)
                    .await?;
            }
            AgentEvent::TextDelta(text) => self.on_text(cx, text).await?,
            AgentEvent::TextEnd => self.text_open = false,
            AgentEvent::ToolStarted(call) => self.on_tool_started(cx, call).await?,
            AgentEvent::ToolFinished {
                id,
                status,
                added,
                removed,
            } => self.on_tool_finished(&id, status, added, removed),
            AgentEvent::Permission {
                id,
                activity,
                detail,
            } => self.on_permission(cx, live, id, activity, detail).await?,
            AgentEvent::PermissionCancelled { id } => {
                self.settle(cx, &id, PermissionDecision::Deny).await;
            }
            AgentEvent::Limit { resets_at } => {
                self.limit = Some(resets_at);
                cx.inner.mark_limited(&self.account, resets_at).await;
            }
            AgentEvent::LimitCleared => cx.inner.clear_limit(&self.account).await,
            AgentEvent::TurnEnded(end) => {
                self.flush(cx, true).await?;
                return Ok(Some(match (end, self.stopping, self.limit) {
                    (TurnEnd::Completed, _, _) => Turn::Completed,
                    (TurnEnd::Interrupted, true, _) => Turn::Stopped,
                    (_, _, Some(_)) => Turn::Limit,
                    (TurnEnd::Interrupted, false, None) => Turn::Interrupted,
                    (TurnEnd::Failed(why), _, None) => Turn::Failed(why),
                }));
            }
            AgentEvent::Exited => {
                let _ = live;
                return Ok(Some(Turn::Failed("the agent program ended".into())));
            }
        }
        Ok(None)
    }
}

/// Runs one turn to its end. The message must already have been sent (or be the `first`
/// event of a turn the provider started by itself).
pub(crate) async fn drive_turn(
    cx: &mut Ctx,
    live: &mut Live,
    stage: Option<AgentStage>,
    first: Option<AgentEvent>,
) -> TurnReport {
    let mut sink = Sink {
        tid: cx.tid.clone(),
        stage,
        account: live.sel.account_id.clone(),
        text_open: false,
        last: None,
        pending: String::new(),
        tools: None,
        tools_dirty: false,
        note_dirty: false,
        perms: Vec::new(),
        perm_at: None,
        limit: None,
        stopping: false,
    };
    let mut stop_at: Option<Instant> = None;
    let mut end: Option<Turn> = None;
    let mut next = first;
    while end.is_none() {
        if let Some(event) = next.take() {
            match sink.on_event(cx, live, event).await {
                Ok(done) => end = done,
                Err(e) => end = Some(Turn::Failed(e.to_string())),
            }
            continue;
        }
        let flush_at = sink.dirty().then_some(cx.next_flush);
        tokio::select! {
            biased;
            cmd = cx.cmds.recv() => match cmd {
                None | Some(RunCmd::Close) => end = Some(Turn::Closed),
                Some(RunCmd::Stop) => {
                    sink.stopping = true;
                    stop_at = Some(Instant::now() + STOP_GRACE);
                    let _ = live.session.interrupt().await;
                }
                Some(RunCmd::Send(text)) => {
                    if let Err(e) = live.session.send(text).await {
                        end = Some(Turn::Failed(e.to_string()));
                    }
                }
                Some(RunCmd::Answer(id, decision, reply)) => {
                    let result = sink.answer(cx, live, &id, decision).await;
                    let _ = reply.send(result);
                }
            },
            event = live.rx.recv() => match event {
                Some(e) => next = Some(e),
                None => end = Some(Turn::Failed("the agent program ended".into())),
            },
            line = cx.raw_rx.recv() => {
                if let Some((dir, line)) = line {
                    cx.log_line(dir, &line).await;
                }
            }
            () = sleep_until(flush_at.unwrap_or_else(Instant::now)), if flush_at.is_some() => {
                if let Err(e) = sink.flush(cx, false).await {
                    end = Some(Turn::Failed(e.to_string()));
                }
            }
            () = sleep_until(sink.perm_at.unwrap_or_else(Instant::now)), if sink.perm_at.is_some() => {
                end = Some(Turn::PermissionTimeout);
            }
            () = sleep_until(stop_at.unwrap_or_else(Instant::now)), if stop_at.is_some() => {
                end = Some(Turn::Stopped);
            }
        }
    }
    let end = end.unwrap_or(Turn::Closed);
    if !matches!(end, Turn::Closed) {
        let _ = sink.flush(cx, true).await;
    }
    // Requests nobody can answer any more (the turn is over) are closed as denied; after a
    // timeout they stay open, because the answer will resume the session.
    if !matches!(end, Turn::PermissionTimeout | Turn::Closed) {
        let open: Vec<RequestId> = sink.perms.iter().map(|(r, _)| r.clone()).collect();
        for id in open {
            sink.settle(cx, &id, PermissionDecision::Deny).await;
        }
    }
    if !matches!(end, Turn::Closed) {
        cx.flush_log().await;
    }
    let (last, text) = match sink.last {
        Some((item, text)) => (Some(item), text),
        None => (None, String::new()),
    };
    TurnReport { end, text, last }
}

// ---------------------------------------------------------------- acquiring

pub(crate) enum Acq {
    Got(Selection, SlotGuard),
    Stopped,
    Closed,
    Failed(String),
}

/// What a run wants a slot for: its first choice and, when the board allows, a reserve.
pub(crate) struct Choice {
    pub project: ProjectId,
    pub primary: Selection,
    pub reserve: Option<Selection>,
}

/// Waits until there is an account to use and a slot in it. While waiting the thread shows
/// why (`InQueue`, or `WaitingAccount` with the reset time). A message the user writes
/// meanwhile is kept in `cx.queued`.
pub(crate) async fn acquire(cx: &mut Ctx, choice: &Choice, class: Class) -> Acq {
    let inner = cx.inner.clone();
    let seq = inner.next_seq();
    loop {
        let mut generation = inner.accounts_gen.subscribe();
        match inner.pick(choice) {
            Pick::Fail(message) => return Acq::Failed(message),
            Pick::Wait { account, resets_at } => {
                let _ = inner
                    .set_status(
                        &cx.tid,
                        Status::Queued,
                        Note::WaitingAccount {
                            account_id: account,
                            resets_at,
                        },
                    )
                    .await;
                let retry = match resets_at {
                    Some(at) => {
                        Duration::from_millis(u64::try_from((at - now_ms()).max(0)).unwrap_or(0))
                    }
                    None => inner.opts.limit_retry,
                };
                let timer = sleep_until(Instant::now() + retry);
                tokio::pin!(timer);
                loop {
                    tokio::select! {
                        _ = generation.changed() => break,
                        () = &mut timer => break,
                        cmd = cx.cmds.recv() => {
                            if let Some(done) = idle_cmd(cx, cmd) {
                                return done;
                            }
                        }
                    }
                }
            }
            Pick::Use(sel) => {
                let (wait, position) = inner.enqueue(&cx.tid, &sel.account_id, class, seq);
                if let Some(position) = position {
                    let _ = inner
                        .set_status(&cx.tid, Status::Queued, Note::InQueue { position })
                        .await;
                }
                let mut waiting = std::pin::pin!(wait.wait());
                loop {
                    tokio::select! {
                        slot = &mut waiting => match slot {
                            Some(slot) => return Acq::Got(sel, slot),
                            None => break, // removed: choose again
                        },
                        _ = generation.changed() => break,
                        cmd = cx.cmds.recv() => {
                            if let Some(done) = idle_cmd(cx, cmd) {
                                return done;
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A command that arrives while no turn runs. Some(..) ends what the run was doing.
fn idle_cmd(cx: &mut Ctx, cmd: Option<RunCmd>) -> Option<Acq> {
    match cmd {
        None | Some(RunCmd::Close) => Some(Acq::Closed),
        Some(RunCmd::Stop) => Some(Acq::Stopped),
        Some(RunCmd::Send(text)) => {
            cx.queued.push(text);
            None
        }
        Some(RunCmd::Answer(_, _, reply)) => {
            let _ = reply.send(Err(Error::NotFound("permission request")));
            None
        }
    }
}

pub(crate) enum Pick {
    Use(Selection),
    Wait {
        account: AccountId,
        resets_at: Option<Millis>,
    },
    Fail(String),
}

enum Usable {
    Yes,
    Limited(Option<Millis>),
    No(String),
}

impl Inner {
    /// Which account to run on now. The reserve is used only when the main account is
    /// limited and the project allows the reserve's account.
    pub fn pick(&self, choice: &Choice) -> Pick {
        let st = self.st();
        let allowed = st
            .projects
            .get(&choice.project)
            .and_then(|p| p.allowed_accounts.clone());
        let check = |sel: &Selection| -> Usable {
            if allowed
                .as_ref()
                .is_some_and(|l| !l.contains(&sel.account_id))
            {
                return Usable::No(
                    "The account chosen for this step is not allowed in this project.".into(),
                );
            }
            let Some(account) = st.accounts.get(&sel.account_id) else {
                return Usable::No("The account chosen for this step no longer exists.".into());
            };
            if !account.models.is_empty() && !account.models.iter().any(|m| m.id == sel.model) {
                return Usable::No(format!(
                    "The model {} is no longer available in account {}. Choose another model.",
                    sel.model, account.name
                ));
            }
            match &account.state {
                AccountState::Ready => Usable::Yes,
                AccountState::Limited { resets_at } => match resets_at {
                    Some(at) if *at <= now_ms() => Usable::Yes,
                    _ => Usable::Limited(*resets_at),
                },
                AccountState::Disconnected | AccountState::KeyMissing => Usable::No(format!(
                    "The account {} is not connected. Log in again.",
                    account.name
                )),
            }
        };
        match check(&choice.primary) {
            Usable::Yes => Pick::Use(choice.primary.clone()),
            Usable::No(message) => Pick::Fail(message),
            Usable::Limited(resets_at) => {
                if let Some(reserve) = &choice.reserve
                    && matches!(check(reserve), Usable::Yes)
                {
                    return Pick::Use(reserve.clone());
                }
                Pick::Wait {
                    account: choice.primary.account_id.clone(),
                    resets_at,
                }
            }
        }
    }
}
