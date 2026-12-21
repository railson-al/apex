//! Loose threads: conversations in the project folder.
//!
//! A thread's session is kept alive and idle after a turn (it holds a slot only while a turn
//! runs) and shut down after `idle_timeout`; the next message resumes it by the provider's
//! session id. Changing the model of the same account resumes the session with the new model;
//! another account or provider cannot resume it, so the new session gets the conversation as
//! text in its first message.

use std::future::Future;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;

use super::autoallow;
use super::placement;
use super::prompts;
use super::runner::{Acq, Choice, Ctx, Live, RunCmd, Turn, acquire, drive_turn, start_session};
use super::scheduler::Class;
use super::{Engine, Inner, RunHandle};
use crate::agent::{Access, AgentEvent};
use crate::error::{Error, Result};
use crate::git;
use crate::model::*;

/// Clears the thread's run record when the run ends, however it ends.
struct RunGuard {
    inner: std::sync::Arc<Inner>,
    tid: ThreadId,
    id: u64,
    done: watch::Sender<bool>,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        {
            let mut st = self.inner.st();
            if let Some(rt) = st.threads.get_mut(&self.tid)
                && rt.run.as_ref().is_some_and(|r| r.id == self.id)
            {
                rt.run = None;
                rt.busy = false;
            }
        }
        let _ = self.done.send(true);
    }
}

/// What became of an answer to a permission request.
enum Delivery {
    /// The session that asked got it.
    Live,
    /// The session is gone: the answer is saved, with a short text of what it was about.
    Recorded(String),
}

/// What the provider is told. Full access is the same as editing without asking: the
/// provider still asks for the rest and the core answers (see `autoallow`).
pub(crate) fn access_for(permission: Permission) -> Access {
    match permission {
        Permission::Ask => Access::Ask,
        Permission::AutoEdit | Permission::Full => Access::AutoEdit,
        Permission::ChatOnly => Access::ReadOnly,
    }
}

impl Engine {
    /// Starts the run of a thread: `make` gets the context and returns the driver.
    pub(crate) fn start_run<F, Fut>(&self, tid: &ThreadId, make: F) -> Result<()>
    where
        F: FnOnce(Ctx) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let inner = &self.inner;
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let (done_tx, done_rx) = watch::channel(false);
        let id = inner.alloc_id();
        {
            let mut st = inner.st();
            let rt = st.threads.get_mut(tid).ok_or(Error::NotFound("thread"))?;
            if rt.run.is_some() {
                return Err(Error::Invalid("the thread is already running".into()));
            }
            rt.run = Some(RunHandle {
                id,
                cmds: cmd_tx,
                done: done_rx,
                account: None,
                ending: false,
            });
        }
        let guard = RunGuard {
            inner: inner.clone(),
            tid: tid.clone(),
            id,
            done: done_tx,
        };
        let cx = Ctx::new(inner.clone(), tid.clone(), cmd_rx);
        let fut = make(cx);
        let started = inner.spawn_with(id, async move {
            let _guard = guard;
            fut.await;
        });
        if started {
            Ok(())
        } else {
            // The guard went with the future that never ran.
            Err(Error::Invalid("the app is closing".into()))
        }
    }

    /// Asks the run of a thread to end and waits for it. `close` ends it without any
    /// word about it in the thread (delete, shutdown); otherwise the user stopped it.
    pub(crate) async fn end_run(&self, tid: &ThreadId, close: bool) -> bool {
        let inner = &self.inner;
        let handle = inner.st().threads.get(tid).and_then(|rt| {
            rt.run
                .as_ref()
                .map(|r| (r.id, r.cmds.clone(), r.done.clone()))
        });
        let Some((id, cmds, mut done)) = handle else {
            return false;
        };
        let cmd = if close { RunCmd::Close } else { RunCmd::Stop };
        let _ = timeout(Duration::from_secs(2), cmds.send(cmd)).await;
        if timeout(Duration::from_secs(10), done.wait_for(|d| *d))
            .await
            .is_err()
        {
            // Dropping the run kills its process tree.
            inner.abort_task(id);
            let _ = timeout(Duration::from_secs(2), done.wait_for(|d| *d)).await;
            if !close {
                self.settle_aborted(tid).await;
            }
        }
        true
    }

    /// A run that had to be aborted could not say anything about how it ended: the thread
    /// would stay Running for ever. The user stopped it, so that is what it says. Nothing
    /// else is settled: the next start works from what is on disk.
    async fn settle_aborted(&self, tid: &ThreadId) {
        let inner = &self.inner;
        inner.set_busy(tid, false);
        let Some(thread) = inner.thread(tid) else {
            return;
        };
        if matches!(thread.status, Status::Running | Status::Queued) {
            let _ = inner
                .set_status(tid, Status::NeedsYou, Note::StoppedByUser)
                .await;
        }
        let _ = inner.store.set_running(tid, false).await;
        // A git killed with the run may have left its lock; the next commit would fail.
        if let Some(worktree) = &thread.worktree
            && let Ok(true) = git::clear_stale_index_lock(worktree).await
        {
            tracing::warn!("removed an index.lock left by a git that was stopped");
        }
    }

    // ------------------------------------------------------------ the API

    pub async fn create_thread(&self, new: NewThread) -> Result<Thread> {
        let inner = &self.inner;
        let project = inner.open_project(&new.project_id)?;
        let text = new.text.trim().to_owned();
        if !text.is_empty() && !project.trusted {
            return Err(Error::NotTrusted);
        }
        inner.check_selection(&project, &new.selection)?;
        let id = ThreadId::generate();
        let title = prompts::title_from(&text);
        // Where it works is settled before the thread exists, so a thread that cannot get its
        // place (a busy folder, a fetch that failed) is never created.
        let (folder, made) = match new.workspace.clone() {
            Workspace::Current { branch } => {
                let gate = inner.folder_gate(&project.id).lock_owned().await;
                if let Some(branch) = branch.filter(|b| !b.is_empty()) {
                    self.switch_folder(&project, &branch).await?;
                }
                (Some(gate), None)
            }
            Workspace::Worktree { base } => {
                let made = inner.make_worktree(&project, &title, &id, base).await?;
                (None, Some(made))
            }
        };
        let result = self
            .start_new_thread(id, title, &new, &project, made.as_ref(), folder)
            .await;
        if result.is_err()
            && let Some(made) = &made
        {
            // Only what was made for this thread: its worktree and its branch.
            if let Err(e) = git::discard(&project.path, &made.worktree).await {
                tracing::warn!(error = %e, "could not remove the worktree of a thread that failed to start");
            }
        }
        result
    }

    /// Adds the thread and gives it its first message. When that fails after the thread was
    /// added and it has a worktree of its own, the thread goes too: nothing half made stays.
    async fn start_new_thread(
        &self,
        id: ThreadId,
        title: String,
        new: &NewThread,
        project: &Project,
        made: Option<&placement::MadeWorktree>,
        folder: Option<tokio::sync::OwnedMutexGuard<()>>,
    ) -> Result<Thread> {
        let inner = &self.inner;
        let text = new.text.trim().to_owned();
        let now = super::now_ms();
        let thread = Thread {
            id,
            project_id: project.id.clone(),
            title,
            description: String::new(),
            status: if text.is_empty() {
                Status::NeedsYou
            } else {
                Status::Queued
            },
            note: if text.is_empty() {
                Note::WriteFirstMessage
            } else {
                Note::Starting
            },
            selection: new.selection.clone(),
            permission: new.permission,
            stage: None,
            position: 0.0,
            branch: made.map(|m| m.worktree.branch.clone()),
            worktree: made.map(|m| m.worktree.path.clone()),
            base: made.map(|m| m.base.clone()),
            stage_models: Default::default(),
            review_rounds: 0,
            review: None,
            plan: None,
            research: None,
            pr: None,
            created_at: now,
            updated_at: now,
        };
        // The gate is ours from the moment the thread exists.
        let _order = inner.add_thread(&thread).await?;
        let started = async {
            if !text.is_empty() {
                inner
                    .add_item(&thread.id, ItemBody::User { text: text.clone() })
                    .await?;
                // The folder gate, when this thread works there, is still ours: the thread
                // says it is starting before anyone else may look at the folder.
                self.dispatch_chat_held(&thread.id, text).await?;
            }
            Ok::<(), Error>(())
        }
        .await;
        drop(folder);
        match started {
            Ok(()) => inner.require_thread(&thread.id),
            Err(e) => {
                if made.is_some() {
                    self.discard_new_thread(&thread.id).await;
                }
                Err(e)
            }
        }
    }

    pub async fn send_message(&self, thread_id: ThreadId, text: String) -> Result<()> {
        let inner = &self.inner;
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(Error::Invalid("the message is empty".into()));
        }
        let gate = inner.gate(&thread_id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&thread_id)?;
        let project = inner.project_of(&thread)?;
        if !project.trusted {
            return Err(Error::NotTrusted);
        }
        if thread.stage.is_some() {
            return self.task_message(thread, text).await;
        }
        if thread.title.is_empty() {
            inner.mutate(&thread_id, |t| t.title = prompts::title_from(&text));
        }
        inner
            .add_item(&thread_id, ItemBody::User { text: text.clone() })
            .await?;
        self.dispatch_chat(&thread_id, text).await
    }

    /// Gives a loose thread's message to its run, starting one when there is none. A thread
    /// that works in the project folder takes the folder's gate while it does, so the branch
    /// is never switched between the look at who is running and the start of a turn.
    async fn dispatch_chat(&self, tid: &ThreadId, text: String) -> Result<()> {
        let folder = {
            let st = self.inner.st();
            st.threads
                .get(tid)
                .filter(|rt| rt.thread.stage.is_none() && rt.thread.worktree.is_none())
                .map(|rt| rt.thread.project_id.clone())
        };
        let _held = match folder {
            Some(project) => Some(self.inner.folder_gate(&project).lock_owned().await),
            None => None,
        };
        self.dispatch_chat_held(tid, text).await
    }

    /// `dispatch_chat` for a caller that already holds the folder gate, if the thread needs it.
    async fn dispatch_chat_held(&self, tid: &ThreadId, text: String) -> Result<()> {
        loop {
            match self.inner.send_to_run(tid, RunCmd::Send(text.clone())) {
                super::Handoff::Taken => return Ok(()),
                super::Handoff::NoRun => return self.start_chat(tid, Some(text)),
                super::Handoff::Ending(mut done) => {
                    let _ = timeout(Duration::from_secs(10), done.wait_for(|d| *d)).await;
                }
                super::Handoff::Full => {
                    return Err(Error::Invalid("the thread is busy, try again".into()));
                }
            }
        }
    }

    fn start_chat(&self, tid: &ThreadId, first: Option<String>) -> Result<()> {
        // Until the driver takes over, the thread already says what is going on.
        let inner = self.inner.clone();
        inner.mutate(tid, |t| {
            t.status = Status::Queued;
            t.note = Note::Starting;
        });
        self.start_run(tid, move |cx| chat_run(cx, first))
    }

    pub async fn stop_thread(&self, id: ThreadId) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        if !self.end_run(&id, false).await
            && matches!(thread.status, Status::Running | Status::Queued)
        {
            inner
                .set_status(&id, Status::NeedsYou, Note::StoppedByUser)
                .await?;
        }
        Ok(())
    }

    pub async fn delete_thread(&self, id: ThreadId) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        self.close_terminals_of(&id).await;
        self.end_run(&id, true).await;
        if let Ok(project) = inner.project_of(&thread) {
            self.remove_worktree_if_clean(&project, &thread).await;
        }
        inner.store.delete_thread(&id).await?;
        inner.st().threads.remove(&id);
        inner.emit(Event::ThreadRemoved { thread_id: id });
        Ok(())
    }

    /// Takes effect on the next run: a running turn or stage goes on as it started. In a task
    /// the choice is for the stage its next run starts in (see `next_agent_stage`), because
    /// stages read their model from the task's `stage_models`, not from `selection`.
    pub async fn set_thread_selection(&self, id: ThreadId, selection: Selection) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        let project = inner.project_of(&thread)?;
        inner.check_selection(&project, &selection)?;
        let stage = super::board::next_agent_stage(&thread);
        inner.mutate(&id, |t| {
            if let Some(stage) = stage {
                t.stage_models.insert(stage, selection.clone());
            }
            t.selection = selection;
        });
        inner.save(&id).await
    }

    /// Takes effect at once, also in the middle of a turn: the run reads it when each request
    /// arrives. Switching to full access also answers what waits now (except what pushes).
    pub async fn set_thread_permission(&self, id: ThreadId, permission: Permission) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let before = inner.require_thread(&id)?;
        inner.mutate(&id, |t| t.permission = permission);
        inner.save(&id).await?;
        if permission != Permission::Full || before.note != Note::WaitingPermission {
            return Ok(());
        }
        // What the session that asked was allowed to do: that is what decides which of its
        // requests may be answered without a person.
        let access = match before.stage {
            Some(Stage::Searching | Stage::Planning) => Access::ReadOnly,
            Some(_) => Access::Sandboxed,
            None => access_for(before.permission),
        };
        let waiting: Vec<RequestId> = inner
            .store
            .page_items(&id, None, 300)
            .await?
            .into_iter()
            .filter_map(|i| match i.body {
                ItemBody::Permission { request }
                    if request.decision.is_none()
                        && autoallow::may_auto_allow(
                            Permission::Full,
                            access,
                            &request.activity,
                            &request.detail,
                        ) =>
                {
                    Some(request.id)
                }
                _ => None,
            })
            .collect();
        let thread = inner.require_thread(&id)?;
        let mut gone = Vec::new();
        let mut failed = None;
        for request_id in waiting {
            match self
                .deliver(&id, request_id, PermissionDecision::Allow)
                .await
            {
                Ok(Delivery::Live) => {}
                Ok(Delivery::Recorded(what)) => gone.push(what),
                // Answered by someone else while we were at it.
                Err(Error::NotFound(_)) => {}
                Err(e) => {
                    failed.get_or_insert(e);
                }
            }
        }
        // Sessions that are gone get one message for all of it, not one each.
        if !gone.is_empty() {
            self.continue_after(&thread, prompts::permissions_allowed_prompt(&gone))
                .await?;
        }
        failed.map_or(Ok(()), Err)
    }

    pub async fn answer_permission(
        &self,
        thread_id: ThreadId,
        request_id: RequestId,
        decision: PermissionDecision,
    ) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&thread_id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&thread_id)?;
        match self.deliver(&thread_id, request_id, decision).await? {
            Delivery::Live => Ok(()),
            Delivery::Recorded(what) => {
                let allowed = !matches!(decision, PermissionDecision::Deny);
                self.continue_after(&thread, prompts::permission_answer_prompt(allowed, &what))
                    .await
            }
        }
    }

    /// Gives an answer to the session that asked. When that session is gone (idle timeout
    /// or restart) the answer is only saved, and the caller continues in a new session.
    /// The thread's gate must be held.
    async fn deliver(
        &self,
        thread_id: &ThreadId,
        request_id: RequestId,
        decision: PermissionDecision,
    ) -> Result<Delivery> {
        let inner = &self.inner;
        let cmds = inner
            .st()
            .threads
            .get(thread_id)
            .and_then(|rt| rt.run.as_ref().map(|r| r.cmds.clone()));
        if let Some(cmds) = cmds {
            let (tx, rx) = oneshot::channel();
            if cmds
                .send(RunCmd::Answer(request_id.clone(), decision, tx))
                .await
                .is_ok()
                && let Ok(result) = rx.await
            {
                match result {
                    Ok(()) => return Ok(Delivery::Live),
                    Err(Error::NotFound(_)) => {} // not one of this session's: settled below
                    Err(e) => return Err(e),
                }
            }
        }
        let mut item = inner
            .store
            .page_items(thread_id, None, 300)
            .await?
            .into_iter()
            .find(|i| matches!(&i.body, ItemBody::Permission { request } if request.id == request_id && request.decision.is_none()))
            .ok_or(Error::NotFound("permission request"))?;
        let mut what = String::new();
        if let ItemBody::Permission { request } = &mut item.body {
            request.decision = Some(decision);
            what = request.detail.chars().take(300).collect();
            if what.trim().is_empty() {
                what = request.activity.target.clone();
            }
        }
        inner.replace_item(&item).await?;
        Ok(Delivery::Recorded(what))
    }

    /// Continues a thread whose session is gone, told what was decided.
    async fn continue_after(&self, thread: &Thread, message: String) -> Result<()> {
        match thread.stage {
            None => self.dispatch_chat(&thread.id, message).await,
            Some(_) => self.resume_task_with(thread, message).await,
        }
    }

    pub async fn resume_thread(&self, id: ThreadId) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        let project = inner.project_of(&thread)?;
        if !project.trusted {
            return Err(Error::NotTrusted);
        }
        // An idle conversation is alive and simply continues; a task may still be wrapping
        // up its last stage, which `start_step` waits for.
        if thread.stage.is_none()
            && matches!(thread.status, Status::Running | Status::Queued)
            && inner
                .st()
                .threads
                .get(&id)
                .is_some_and(|rt| rt.run.is_some())
        {
            return Err(Error::Invalid("the thread is already running".into()));
        }
        match thread.stage {
            None => {
                self.dispatch_chat(&id, prompts::CONTINUE_CHAT.to_owned())
                    .await
            }
            Some(_) => self.resume_task(thread).await,
        }
    }
}

impl Inner {
    /// The account must exist and be allowed in the project.
    pub fn check_selection(&self, project: &Project, selection: &Selection) -> Result<()> {
        let st = self.st();
        if !st.accounts.contains_key(&selection.account_id) {
            return Err(Error::Invalid("that account does not exist".into()));
        }
        if project
            .allowed_accounts
            .as_ref()
            .is_some_and(|list| !list.contains(&selection.account_id))
        {
            return Err(Error::Invalid(
                "that account is not allowed in this project".into(),
            ));
        }
        Ok(())
    }

    pub async fn fail_thread(&self, tid: &ThreadId, message: String) {
        self.mutate(tid, |t| {
            t.status = Status::Failed;
            t.note = Note::Failed {
                message: message.clone(),
            };
        });
        if self
            .add_item(tid, ItemBody::Error { message })
            .await
            .is_err()
        {
            let _ = self.save(tid).await;
        }
    }
}

// ----------------------------------------------------------------- the driver

enum Idle {
    Message(String),
    Event(AgentEvent),
    End,
    Closed,
}

enum Flow {
    Idle,
    Retry(String),
    End,
    Closed,
}

enum Input {
    Text(String),
    Event(AgentEvent),
}

/// Owns the provider session of a loose thread: turn after turn, idle in between.
pub(crate) async fn chat_run(mut cx: Ctx, first: Option<String>) {
    let mut live: Option<Live> = None;
    let mut next = first;
    let mut closed = false;
    loop {
        loop {
            let input = match next.take().or_else(|| cx.take_queued()) {
                Some(text) => Input::Text(text),
                None => match idle(&mut cx, &mut live).await {
                    Idle::Message(text) => Input::Text(text),
                    Idle::Event(event) => Input::Event(event),
                    // Closed while waiting for the user: no turn is cut, so the thread
                    // ends cleanly instead of showing up as interrupted at the next start.
                    Idle::End | Idle::Closed => break,
                },
            };
            match chat_turn(&mut cx, &mut live, input).await {
                Flow::Idle => {}
                Flow::Retry(text) => next = Some(text),
                Flow::End => break,
                Flow::Closed => {
                    closed = true;
                    break;
                }
            }
        }
        if closed {
            break;
        }
        // No more commands from now on; one written just before this moment goes on.
        cx.inner.set_ending(&cx.tid, true);
        while let Ok(cmd) = cx.cmds.try_recv() {
            if let RunCmd::Send(text) = cmd {
                cx.queued.push(text);
            }
        }
        if cx.queued.is_empty() {
            break;
        }
        cx.inner.set_ending(&cx.tid, false);
    }
    if let Some(l) = live.take() {
        l.close().await;
    }
    cx.flush_log().await;
    if !closed {
        let _ = cx.inner.store.set_running(&cx.tid, false).await;
    }
}

async fn recv_live(live: &mut Option<Live>) -> Option<AgentEvent> {
    match live {
        Some(l) => l.rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn idle(cx: &mut Ctx, live: &mut Option<Live>) -> Idle {
    let timer = tokio::time::sleep(cx.inner.opts.idle_timeout);
    tokio::pin!(timer);
    loop {
        tokio::select! {
            cmd = cx.cmds.recv() => match cmd {
                None | Some(RunCmd::Close) => return Idle::Closed,
                Some(RunCmd::Stop) => return Idle::End,
                Some(RunCmd::Send(text)) => return Idle::Message(text),
                Some(RunCmd::Answer(_, _, reply)) => {
                    let _ = reply.send(Err(Error::NotFound("permission request")));
                }
            },
            event = recv_live(live) => match event {
                None | Some(AgentEvent::Exited) => return Idle::End,
                Some(event) => return Idle::Event(event),
            },
            line = cx.raw_rx.recv() => {
                if let Some((dir, line)) = line {
                    cx.log_line(dir, &line).await;
                }
            }
            () = &mut timer => return Idle::End,
        }
    }
}

async fn chat_turn(cx: &mut Ctx, live: &mut Option<Live>, input: Input) -> Flow {
    let inner = cx.inner.clone();
    let tid = cx.tid.clone();
    let Some(thread) = inner.thread(&tid) else {
        return Flow::End;
    };
    let Ok(project) = inner.project_of(&thread) else {
        return Flow::End;
    };
    if !project.trusted {
        inner.fail_thread(&tid, Error::NotTrusted.to_string()).await;
        return Flow::End;
    }
    let (text, first_event) = match input {
        Input::Text(text) => (Some(text), None),
        Input::Event(event) => (None, Some(event)),
    };
    // A slot, unless this is the rest of a turn that already has one.
    let mut slot = None;
    let mut sel = live.as_ref().map(|l| l.sel.clone());
    if let Some(text) = &text {
        let choice = Choice {
            project: thread.project_id.clone(),
            primary: thread.selection.clone(),
            reserve: None,
        };
        // What the user wrote while waiting joins this message.
        let mut text = text.clone();
        match acquire(cx, &choice, Class::Loose).await {
            Acq::Got(s, guard) => {
                sel = Some(s);
                slot = Some(guard);
            }
            Acq::Stopped => {
                let _ = inner
                    .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                    .await;
                return Flow::End;
            }
            Acq::Closed => return Flow::Closed,
            Acq::Failed(message) => {
                inner.fail_thread(&tid, message).await;
                return Flow::End;
            }
        }
        if let Some(more) = cx.take_queued() {
            text = format!("{text}\n\n{more}");
        }
        return chat_run_turn(cx, live, &thread, &project, sel, slot, Some(text), None).await;
    }
    chat_run_turn(cx, live, &thread, &project, sel, slot, None, first_event).await
}

#[allow(clippy::too_many_arguments)]
async fn chat_run_turn(
    cx: &mut Ctx,
    live: &mut Option<Live>,
    thread: &Thread,
    project: &Project,
    sel: Option<Selection>,
    slot: Option<super::scheduler::SlotGuard>,
    text: Option<String>,
    first_event: Option<AgentEvent>,
) -> Flow {
    let inner = cx.inner.clone();
    let tid = cx.tid.clone();
    let Some(sel) = sel else {
        return Flow::End;
    };
    // A session that is alive keeps running in a folder that may be gone by now: the thread
    // says so instead of sending the agent on blind.
    if let Some(wt) = &thread.worktree
        && thread.stage.is_none()
        && !tokio::fs::try_exists(wt).await.unwrap_or(false)
    {
        if let Some(old) = live.take() {
            old.close().await;
        }
        inner
            .fail_thread(&tid, Error::WorktreeGone(wt.clone()).to_string())
            .await;
        return Flow::End;
    }
    let access = access_for(thread.permission);
    // A session that cannot be resumed is told the conversation so far, as text.
    let mut needs_context = false;
    if text.is_some()
        && live
            .as_ref()
            .is_none_or(|l| l.sel != sel || l.access != access)
    {
        if let Some(old) = live.take() {
            old.close().await;
        }
        let internal = inner.internal(&tid);
        let resume = internal
            .chat
            .session_id
            .clone()
            .filter(|_| internal.chat.account.as_ref() == Some(&sel.account_id));
        needs_context = resume.is_none();
        // Its worktree when it has one; never the project folder in its place.
        let cwd = match inner.work_dir(thread) {
            Ok(Some(dir)) => dir,
            Ok(None) => project.path.clone(),
            Err(e) => {
                inner.fail_thread(&tid, e.to_string()).await;
                return Flow::End;
            }
        };
        match start_session(cx, None, &sel, access, cwd, resume).await {
            Ok(l) => *live = Some(l),
            Err(e) => {
                inner.fail_thread(&tid, e.to_string()).await;
                return Flow::End;
            }
        }
    }
    let Some(l) = live.as_mut() else {
        return Flow::End;
    };
    inner.set_busy(&tid, true);
    let _ = inner
        .set_status(&tid, Status::Running, Note::Working { activity: None })
        .await;
    if let Some(mut text) = text {
        if needs_context && let Ok(mut items) = inner.store.page_items(&tid, None, 400).await {
            // The message itself is already the last item.
            if matches!(items.last(), Some(Item { body: ItemBody::User { text: t }, .. }) if t.trim() == text.trim())
            {
                items.pop();
            }
            text = prompts::with_transcript(&items, &text);
        }
        if let Err(e) = l.session.send(text).await {
            inner.set_busy(&tid, false);
            inner.fail_thread(&tid, e.to_string()).await;
            return Flow::End;
        }
    }
    let report = drive_turn(cx, l, None, first_event).await;
    inner.set_busy(&tid, false);
    drop(slot);
    match report.end {
        Turn::Completed => {
            let _ = inner
                .set_status(&tid, Status::NeedsYou, Note::Answered)
                .await;
            Flow::Idle
        }
        Turn::Interrupted => {
            let _ = inner
                .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                .await;
            Flow::Idle
        }
        Turn::Stopped => {
            let _ = inner
                .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                .await;
            Flow::End
        }
        Turn::Failed(message) => {
            inner.fail_thread(&tid, message).await;
            Flow::End
        }
        Turn::Limit => {
            // The account is limited now: the next round waits for it and carries on.
            if let Some(l) = live.take() {
                l.close().await;
            }
            Flow::Retry(prompts::CONTINUE_CHAT.to_owned())
        }
        Turn::PermissionTimeout => Flow::End,
        Turn::Closed => Flow::Closed,
    }
}
