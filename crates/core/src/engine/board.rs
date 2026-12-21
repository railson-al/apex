//! The board: tasks that move through Searching, Planning, Implementation and Review on
//! their own and stop at two decisions, the plan and the merge.
//!
//! One pipeline run owns a task from the moment it leaves To do. Each stage is a new
//! provider session that gets only text: the task and the outputs of earlier stages. The
//! stage holds one slot of its account from start to end. The core, not the agent, commits
//! the result of Implementation and pushes and opens the PR when Review approves.

use std::path::PathBuf;

use super::prompts::{self, Parsed};
use super::runner::{Acq, Choice, Ctx, Halt, Live, Turn, acquire, drive_turn, start_session};
use super::scheduler::Class;
use super::{Engine, Inner, RunCmd};
use crate::agent::Access;
use crate::error::{Error, Result};
use crate::git::{self, CommitOutcome, RemoveOutcome};
use crate::model::*;

pub(crate) enum Mode {
    /// A new session with the whole prompt, plus what the user or the review asked for.
    Fresh { feedback: Option<String> },
    /// Say this to the session of the stage when it can be resumed; else a fresh one.
    Continue(String),
}

pub(crate) enum Step {
    Stage(AgentStage, Mode),
    /// Push and open the PR. `anyway`: the user took the task on although Review did not
    /// approve it. What Review said then goes into the PR as open points.
    Publish {
        anyway: bool,
    },
}

enum Flow {
    Next(Step),
    End,
    /// The run ends and does not go on by itself: the user stopped it, or it failed in a way
    /// that needs their decision. What they wrote before is not a request to go on.
    Held,
    Closed,
}

const NO_BOARD: &str = "Connect an account before using the board.";
const RESUME_MESSAGE: &str = "The application was interrupted while you worked. Continue where \
you stopped and finish the stage.";

fn rank(stage: Stage) -> u8 {
    match stage {
        Stage::Backlog => 0,
        Stage::Todo => 1,
        Stage::Searching => 2,
        Stage::Planning => 3,
        Stage::Implementation => 4,
        Stage::Review => 5,
        Stage::Done => 6,
    }
}

fn agent_stage(stage: Stage) -> Option<AgentStage> {
    match stage {
        Stage::Searching => Some(AgentStage::Searching),
        Stage::Planning => Some(AgentStage::Planning),
        Stage::Implementation => Some(AgentStage::Implementation),
        Stage::Review => Some(AgentStage::Review),
        Stage::Backlog | Stage::Todo | Stage::Done => None,
    }
}

/// The agent stage the next run of a task starts in, which is the one its picked model is
/// for: before the task starts the first stage; in an agent stage that stage (what Resume,
/// a message or a returned plan run), except after too many review rounds, where Resume
/// goes back to Implementation; in Done the stage a message returns the task to.
pub(crate) fn next_agent_stage(thread: &Thread) -> Option<AgentStage> {
    match thread.stage? {
        Stage::Backlog | Stage::Todo => Some(AgentStage::Searching),
        Stage::Review if matches!(thread.note, Note::TooManyRounds { .. }) => {
            Some(AgentStage::Implementation)
        }
        Stage::Done => Some(AgentStage::Implementation),
        s => agent_stage(s),
    }
}

const STAGES: [AgentStage; 4] = [
    AgentStage::Searching,
    AgentStage::Planning,
    AgentStage::Implementation,
    AgentStage::Review,
];

impl Inner {
    /// The project's own rules, else the default ones.
    pub fn board_for(&self, project: &ProjectId) -> Option<BoardConfig> {
        let st = self.st();
        st.project_boards
            .get(project)
            .or(st.board.as_ref())
            .cloned()
    }

    /// The model of a stage: this task's choice, then the project's, then the default's.
    /// The reserve always comes from the board.
    fn stage_config(&self, thread: &Thread, stage: AgentStage) -> Result<StageConfig> {
        let board = self
            .board_for(&thread.project_id)
            .ok_or_else(|| Error::Invalid(NO_BOARD.into()))?;
        let mut cfg = board
            .stages
            .get(&stage)
            .cloned()
            .ok_or_else(|| Error::Invalid(NO_BOARD.into()))?;
        if let Some(own) = thread.stage_models.get(&stage) {
            cfg.selection = own.clone();
        }
        Ok(cfg)
    }

    /// A task that is not working shows, as its model, the one its next run will really use
    /// (the stage's own choice, else the project's rules), so the picker never lies. While a
    /// stage runs, `selection` is the account it started on.
    /// True when the thread changed (and needs saving).
    pub(crate) fn align_selection(&self, tid: &ThreadId) -> bool {
        let Some(thread) = self.thread(tid) else {
            return false;
        };
        let Some(stage) = next_agent_stage(&thread) else {
            return false;
        };
        let Ok(cfg) = self.stage_config(&thread, stage) else {
            return false;
        };
        cfg.selection != thread.selection
            && self.mutate(tid, |t| t.selection = cfg.selection).is_some()
    }

    fn end_of_column(&self, project: &ProjectId, stage: Stage) -> f64 {
        self.st()
            .threads
            .values()
            .filter(|rt| &rt.thread.project_id == project && rt.thread.stage == Some(stage))
            .map(|rt| rt.thread.position)
            .fold(0.0, f64::max)
            + 1.0
    }
}

/// What the repository still lacks for a task to get to its pull request. Cheap and local, no
/// network: asked before the first agent stage so that no agent spends quota on work that
/// could only be lost at the end. Whether `gh` is signed in is not asked here.
async fn lacking(inner: &Inner, project: &Project) -> Result<Option<Missing>> {
    if git::head_commit(&project.path).await?.is_none() {
        return Ok(Some(Missing::Commit));
    }
    if !git::has_remote(&project.path).await? {
        return Ok(Some(Missing::Remote));
    }
    if inner.program("gh").await.is_err() {
        return Ok(Some(Missing::Gh));
    }
    Ok(None)
}

async fn fail(inner: &Inner, tid: &ThreadId, message: String) {
    inner.set_busy(tid, false);
    inner.fail_thread(tid, message).await;
}

impl Engine {
    pub async fn create_task(&self, task: NewTask) -> Result<Thread> {
        let inner = &self.inner;
        let project = inner.open_project(&task.project_id)?;
        if task.title.trim().is_empty() {
            return Err(Error::Invalid("the task needs a title".into()));
        }
        if task.queue && !project.trusted {
            return Err(Error::NotTrusted);
        }
        let board = inner
            .board_for(&project.id)
            .ok_or_else(|| Error::Invalid(NO_BOARD.into()))?;
        for selection in task.stage_models.values() {
            inner.check_selection(&project, selection)?;
        }
        let selection = task
            .stage_models
            .get(&AgentStage::Searching)
            .or_else(|| {
                board
                    .stages
                    .get(&AgentStage::Searching)
                    .map(|c| &c.selection)
            })
            .cloned()
            .ok_or_else(|| Error::Invalid(NO_BOARD.into()))?;
        let stage = if task.queue {
            Stage::Todo
        } else {
            Stage::Backlog
        };
        let now = super::now_ms();
        // Tasks start with what the user chose as the default; the stages ignore it, only
        // the answers to their permission requests follow it.
        let permission = inner.st().settings.default_permission;
        let thread = Thread {
            id: ThreadId::generate(),
            project_id: project.id.clone(),
            title: task.title.trim().to_owned(),
            description: task.description.trim().to_owned(),
            status: if task.queue {
                Status::Queued
            } else {
                Status::NeedsYou
            },
            note: Note::None,
            selection,
            permission,
            stage: Some(stage),
            position: inner.end_of_column(&project.id, stage),
            branch: None,
            worktree: None,
            base: None,
            stage_models: task.stage_models,
            review_rounds: 0,
            review: None,
            plan: None,
            research: None,
            pr: None,
            created_at: now,
            updated_at: now,
        };
        // Held until the task is started (or not), like `create_thread` does.
        let _order = inner.add_thread(&thread).await?;
        if task.queue {
            self.start_queued_task(&thread.id).await?;
        }
        inner.require_thread(&thread.id)
    }

    /// A task in To do waits for a slot of its Searching account.
    pub(crate) async fn start_queued_task(&self, tid: &ThreadId) -> Result<()> {
        self.start_step(
            tid,
            Step::Stage(AgentStage::Searching, Mode::Fresh { feedback: None }),
        )
        .await
    }

    async fn start_step(&self, tid: &ThreadId, step: Step) -> Result<()> {
        let inner = self.inner.clone();
        // The run that just set the status the user acted on is still wrapping up.
        let ending = {
            let st = inner.st();
            st.threads
                .get(tid)
                .and_then(|rt| rt.run.as_ref().map(|r| (r.done.clone(), rt.thread.status)))
        };
        if let Some((mut done, status)) = ending {
            if matches!(status, Status::Running | Status::Queued) {
                return Err(Error::Invalid("the task is already running".into()));
            }
            let _ = tokio::time::timeout(std::time::Duration::from_secs(10), done.wait_for(|d| *d))
                .await;
        }
        inner
            .set_status(tid, Status::Queued, Note::Starting)
            .await?;
        let started = self.start_run(tid, move |cx| pipeline(cx, step));
        if started.is_err() {
            let _ = inner
                .set_status(tid, Status::NeedsYou, Note::Interrupted)
                .await;
        }
        started
    }

    fn require_task(&self, id: &ThreadId) -> Result<(Thread, Project)> {
        let thread = self.inner.require_thread(id)?;
        if thread.stage.is_none() {
            return Err(Error::Invalid("this is a conversation, not a task".into()));
        }
        let project = self.inner.project_of(&thread)?;
        if !project.trusted {
            return Err(Error::NotTrusted);
        }
        Ok((thread, project))
    }

    pub async fn approve_plan(&self, id: ThreadId) -> Result<()> {
        let gate = self.inner.gate(&id)?;
        let _order = gate.lock().await;
        let (thread, _) = self.require_task(&id)?;
        if !plan_waiting(&thread) {
            return Err(Error::Invalid(
                "the plan is not waiting for approval".into(),
            ));
        }
        self.start_step(
            &id,
            Step::Stage(AgentStage::Implementation, Mode::Fresh { feedback: None }),
        )
        .await
    }

    /// Review stopped the task after too many rounds, and the user takes it on as it is: the
    /// branch is pushed and the PR opened as if Review had approved, with what Review still
    /// held against the change listed in the PR as open points.
    pub async fn approve_review(&self, id: ThreadId) -> Result<()> {
        let inner = &self.inner;
        // Under the gate a second click finds the task already publishing, and a stage that
        // is still wrapping up finishes before the state is read.
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let (thread, _) = self.require_task(&id)?;
        if !review_stopped(&thread) {
            return Err(Error::Invalid(
                "the review is not waiting for your decision".into(),
            ));
        }
        let Some(wt) = thread.worktree.clone() else {
            return Err(Error::Invalid("the task has no worktree to publish".into()));
        };
        if !tokio::fs::try_exists(&wt).await.unwrap_or(false) {
            return Err(Error::WorktreeGone(wt));
        }
        // The pull request holds what was committed, which is what Review saw. Something
        // changed since (the user, say) would be left out of it without a word.
        if !git::tree_state(&wt).await?.is_clean() {
            return Err(Error::Invalid(
                "the worktree has uncommitted changes: commit or discard them first".into(),
            ));
        }
        if thread.review.is_none() {
            // A task stopped before reviews were kept as data: its text is all there is.
            let summary = inner
                .internal(&id)
                .stages
                .get(&AgentStage::Review)
                .and_then(|r| r.output.clone())
                .unwrap_or_default();
            inner.mutate(&id, |t| {
                t.review = Some(ReviewReport {
                    verdict: ReviewVerdict::Rejected,
                    summary,
                    problems: Vec::new(),
                    manual_checks: Vec::new(),
                });
            });
        }
        inner.add_item(&id, ItemBody::ApprovedAnyway).await?;
        self.start_step(&id, Step::Publish { anyway: true }).await
    }

    pub async fn request_plan_change(&self, id: ThreadId, text: String) -> Result<()> {
        let gate = self.inner.gate(&id)?;
        let _order = gate.lock().await;
        let (thread, _) = self.require_task(&id)?;
        self.plan_change(&thread, text).await
    }

    async fn plan_change(&self, thread: &Thread, text: String) -> Result<()> {
        if !plan_waiting(thread) {
            return Err(Error::Invalid(
                "the plan is not waiting for approval".into(),
            ));
        }
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(Error::Invalid("say what should change".into()));
        }
        self.inner
            .add_item(&thread.id, ItemBody::User { text: text.clone() })
            .await?;
        self.start_step(
            &thread.id,
            Step::Stage(AgentStage::Planning, Mode::Continue(text)),
        )
        .await
    }

    /// From Done back to Implementation. The PR stays; later pushes update it.
    pub async fn return_task(&self, id: ThreadId, text: Option<String>) -> Result<()> {
        let gate = self.inner.gate(&id)?;
        let _order = gate.lock().await;
        let (thread, _) = self.require_task(&id)?;
        self.return_to_implementation(&thread, text).await
    }

    async fn return_to_implementation(&self, thread: &Thread, text: Option<String>) -> Result<()> {
        check_returnable(thread)?;
        let feedback = text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        if let Some(text) = &feedback {
            self.inner
                .add_item(&thread.id, ItemBody::User { text: text.clone() })
                .await?;
        }
        self.start_step(
            &thread.id,
            Step::Stage(AgentStage::Implementation, Mode::Fresh { feedback }),
        )
        .await
    }

    /// What a message means for a task: it goes to the agent that is working, continues the
    /// stage's session, asks for plan changes or returns the task.
    pub(crate) async fn task_message(&self, thread: Thread, text: String) -> Result<()> {
        let inner = &self.inner;
        let tid = thread.id.clone();
        // The thread shows the message once, whichever way it goes on.
        let mut recorded = false;
        loop {
            let running = inner
                .st()
                .threads
                .get(&tid)
                .is_some_and(|rt| rt.run.is_some());
            if !running {
                break;
            }
            if !recorded {
                inner
                    .add_item(&tid, ItemBody::User { text: text.clone() })
                    .await?;
                recorded = true;
            }
            match inner.send_to_run(&tid, RunCmd::Send(text.clone())) {
                super::Handoff::Taken => return Ok(()),
                super::Handoff::NoRun => break,
                // The run is wrapping up: once it is over the task is idle, and the
                // message means what it means for an idle task.
                super::Handoff::Ending(mut done) => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        done.wait_for(|d| *d),
                    )
                    .await;
                }
                super::Handoff::Full => {
                    return Err(Error::Invalid("the task is busy, try again".into()));
                }
            }
        }
        let thread = inner.require_thread(&tid)?;
        let step = message_step(&thread, &text)?;
        if !recorded {
            inner.add_item(&tid, ItemBody::User { text }).await?;
        }
        self.start_step(&tid, step).await
    }

    /// Continues a stage after a permission answer that came late.
    pub(crate) async fn resume_task_with(&self, thread: &Thread, message: String) -> Result<()> {
        let Some(stage) = thread.stage.and_then(agent_stage) else {
            return Err(Error::Invalid(
                "the task is not in a stage with an agent".into(),
            ));
        };
        self.start_step(&thread.id, Step::Stage(stage, Mode::Continue(message)))
            .await
    }

    /// After a crash, a stop or a failure: runs the stage again, resuming its session when
    /// there is one.
    pub(crate) async fn resume_task(&self, thread: Thread) -> Result<()> {
        let inner = &self.inner;
        let Some(stage) = thread.stage else {
            return Ok(());
        };
        match stage {
            Stage::Backlog => Err(Error::Invalid("move the task to To do first".into())),
            Stage::Todo => self.start_queued_task(&thread.id).await,
            Stage::Done => {
                // Publishing failed, was stopped, or was cut short by a crash or a close.
                let publishing = match thread.status {
                    Status::Failed => true,
                    Status::NeedsYou => {
                        matches!(thread.note, Note::StoppedByUser | Note::Interrupted)
                    }
                    _ => false,
                };
                if publishing {
                    // A task approved anyway publishes with its open points again.
                    self.start_step(&thread.id, Step::Publish { anyway: false })
                        .await
                } else {
                    Err(Error::Invalid("there is nothing to resume".into()))
                }
            }
            s => {
                let Some(agent) = agent_stage(s) else {
                    return Ok(());
                };
                if plan_waiting(&thread) {
                    return Err(Error::Invalid("approve the plan or ask for changes".into()));
                }
                if matches!(thread.note, Note::TooManyRounds { .. }) {
                    // The count stays at the limit, so the next rejection stops the task
                    // again: this allows exactly one more round.
                    let feedback = inner
                        .internal(&thread.id)
                        .stages
                        .get(&AgentStage::Review)
                        .and_then(|r| r.output.clone());
                    return self
                        .start_step(
                            &thread.id,
                            Step::Stage(AgentStage::Implementation, Mode::Fresh { feedback }),
                        )
                        .await;
                }
                self.start_step(
                    &thread.id,
                    Step::Stage(agent, Mode::Continue(RESUME_MESSAGE.to_owned())),
                )
                .await
            }
        }
    }

    pub async fn move_task(&self, id: ThreadId, stage: Stage, position: Option<f64>) -> Result<()> {
        let inner = &self.inner;
        let gate = inner.gate(&id)?;
        let _order = gate.lock().await;
        let thread = inner.require_thread(&id)?;
        let Some(current) = thread.stage else {
            return Err(Error::Invalid("only tasks move on the board".into()));
        };
        if stage == Stage::Done {
            return Err(Error::Invalid("a task reaches Done by itself".into()));
        }
        let position = position.unwrap_or_else(|| inner.end_of_column(&thread.project_id, stage));
        if current == stage {
            inner.mutate(&id, |t| t.position = position);
            return inner.save(&id).await;
        }
        let project = inner.project_of(&thread)?;
        if !matches!(stage, Stage::Backlog) && !project.trusted {
            return Err(Error::NotTrusted);
        }
        // Whatever runs stops first.
        self.end_run(&id, false).await;
        if rank(stage) < rank(current) {
            let from = agent_stage(stage);
            inner.mutate_internal(&id, |i| {
                for s in STAGES {
                    if from.is_none_or(|f| s >= f) {
                        i.stages.remove(&s);
                    }
                }
                i.resumable = None;
            });
            inner.save_internal(&id).await?;
            inner.mutate(&id, |t| {
                if from.is_none_or(|f| f <= AgentStage::Searching) {
                    t.research = None;
                }
                if from.is_none_or(|f| f <= AgentStage::Planning) {
                    t.plan = None;
                }
                if from.is_none_or(|f| f <= AgentStage::Implementation) {
                    t.review_rounds = 0;
                }
                // Review is the last stage, so every way back leaves it behind.
                t.review = None;
            });
        }
        inner.mutate(&id, |t| {
            t.stage = Some(stage);
            t.position = position;
        });
        inner.align_selection(&id);
        match stage {
            Stage::Backlog => {
                inner.set_status(&id, Status::NeedsYou, Note::None).await?;
                inner.save(&id).await
            }
            Stage::Todo => {
                inner.save(&id).await?;
                self.start_queued_task(&id).await
            }
            other => {
                let Some(agent) = agent_stage(other) else {
                    return Ok(());
                };
                inner.save(&id).await?;
                self.start_step(&id, Step::Stage(agent, Mode::Fresh { feedback: None }))
                    .await
            }
        }
    }

    /// Removes the task's worktree when nothing in it would be lost.
    pub(crate) async fn remove_worktree_if_clean(
        &self,
        project: &Project,
        thread: &Thread,
    ) -> bool {
        let (Some(path), Some(branch)) = (&thread.worktree, &thread.branch) else {
            return false;
        };
        let merged = thread
            .pr
            .as_ref()
            .is_some_and(|p| p.state == PrState::Merged);
        match git::remove(
            &project.path,
            &self.inner.data_dir,
            path,
            branch,
            merged,
            None,
            thread.base.as_ref(),
        )
        .await
        {
            Ok(RemoveOutcome::Removed { .. }) => true,
            Ok(RemoveOutcome::Dirty) => false,
            Err(e) => {
                tracing::warn!(error = %e, "could not remove a worktree");
                false
            }
        }
    }
}

/// Only a task in Done with an open pull request can go back to Implementation.
fn check_returnable(thread: &Thread) -> Result<()> {
    if thread.stage != Some(Stage::Done) {
        return Err(Error::Invalid("only a task in Done can be returned".into()));
    }
    if thread
        .pr
        .as_ref()
        .is_some_and(|p| matches!(p.state, PrState::Merged | PrState::Closed))
    {
        return Err(Error::Invalid("the pull request is already closed".into()));
    }
    Ok(())
}

/// What a message means for a task that has no run: a plan waiting for approval is asked to
/// change, a task in Done goes back to Implementation with the message as feedback, and a
/// task in a stage with an agent continues that stage. The one place that says so, for the
/// API and for a run that is about to end.
pub(crate) fn message_step(thread: &Thread, text: &str) -> Result<Step> {
    let text = text.trim().to_owned();
    if plan_waiting(thread) {
        return Ok(Step::Stage(AgentStage::Planning, Mode::Continue(text)));
    }
    match thread.stage.unwrap_or(Stage::Backlog) {
        Stage::Backlog | Stage::Todo => Err(Error::Invalid("the task has not started".into())),
        Stage::Done => {
            check_returnable(thread)?;
            Ok(Step::Stage(
                AgentStage::Implementation,
                Mode::Fresh {
                    feedback: Some(text),
                },
            ))
        }
        s => agent_stage(s)
            .map(|agent| Step::Stage(agent, Mode::Continue(text)))
            .ok_or_else(|| Error::Invalid("the task cannot take a message now".into())),
    }
}

/// Review sent the task back as often as the rules allow and it waits for the user.
fn review_stopped(thread: &Thread) -> bool {
    thread.stage == Some(Stage::Review)
        && thread.status == Status::NeedsYou
        && matches!(thread.note, Note::TooManyRounds { .. })
}

fn plan_waiting(thread: &Thread) -> bool {
    thread.stage == Some(Stage::Planning)
        && thread.status == Status::NeedsYou
        && thread.note == Note::PlanReady
}

// ---------------------------------------------------------------- the driver

pub(crate) async fn pipeline(mut cx: Ctx, first: Step) {
    let mut step = first;
    let mut closed = false;
    loop {
        let flow = match step {
            Step::Stage(stage, mode) => run_stage(&mut cx, stage, mode).await,
            Step::Publish { anyway } => publish(&mut cx, anyway).await,
        };
        // A stop sent while git was committing (which is let finish) takes effect before
        // the next stage starts. What the user wrote stays queued for that stage.
        let flow = match flow {
            Flow::Next(next) => match cx.drain_cmds() {
                None => {
                    step = next;
                    continue;
                }
                Some(Halt::Stop) => {
                    cx.inner.set_busy(&cx.tid, false);
                    let _ = cx
                        .inner
                        .set_status(&cx.tid, Status::NeedsYou, Note::StoppedByUser)
                        .await;
                    Flow::Held
                }
                Some(Halt::Close) => Flow::Closed,
            },
            other => other,
        };
        if matches!(flow, Flow::Closed) {
            closed = true;
        }
        // No more commands from now on, so a message written during the last moments (the
        // commit, the push) is not lost: it goes on as it would to an idle task. The
        // run's own `ending` flag and the sender's check share one lock.
        cx.inner.set_ending(&cx.tid, true);
        let halt = cx.drain_cmds();
        if closed || halt.is_some() || matches!(flow, Flow::Held) {
            closed |= halt == Some(Halt::Close);
            break;
        }
        let Some(thread) = cx.inner.thread(&cx.tid) else {
            break;
        };
        let Some(text) = cx.take_queued() else {
            break;
        };
        match message_step(&thread, &text) {
            Ok(next) => {
                let _ = cx
                    .inner
                    .set_status(&cx.tid, Status::Queued, Note::Starting)
                    .await;
                cx.inner.set_ending(&cx.tid, false);
                step = next;
            }
            // The message was shown in the thread but means nothing in this state: the
            // task stays as it is.
            Err(_) => break,
        }
    }
    cx.flush_log().await;
    if !closed {
        // Waiting for the user, the picker shows what the next run will use.
        if cx.inner.align_selection(&cx.tid) {
            let _ = cx.inner.save(&cx.tid).await;
        }
        let _ = cx.inner.store.set_running(&cx.tid, false).await;
    }
}

/// The worktree of the task, made when it leaves To do.
async fn ensure_worktree(inner: &Inner, project: &Project, tid: &ThreadId) -> Result<PathBuf> {
    let thread = inner.require_thread(tid)?;
    if let Some(path) = thread.worktree {
        return if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            Ok(path)
        } else {
            Err(Error::Invalid(format!(
                "the worktree {} is gone",
                path.display()
            )))
        };
    }
    // From the base the settings say (`origin/<default>`, fetched first, or the local branch).
    let made = inner
        .make_worktree(project, &thread.title, tid, None)
        .await?;
    let wt = made.worktree;
    inner.mutate(tid, |t| {
        t.worktree = Some(wt.path.clone());
        t.branch = Some(wt.branch.clone());
        t.base = Some(made.base.clone());
    });
    if let Err(e) = inner.save(tid).await {
        // The task does not know about the worktree: take it back rather than leave it.
        let _ = git::discard(&project.path, &wt).await;
        inner.mutate(tid, |t| {
            t.worktree = None;
            t.branch = None;
            t.base = None;
        });
        return Err(e);
    }
    Ok(wt.path)
}

fn stage_text(parsed: &Parsed) -> String {
    match parsed {
        Parsed::Research(text) => text.clone(),
        Parsed::Plan(plan) => prompts::plan_text(plan),
        Parsed::Implementation { summary, tests, .. } => {
            if tests.is_empty() {
                summary.clone()
            } else {
                format!("{summary}\nTests:\n- {}", tests.join("\n- "))
            }
        }
        Parsed::Review {
            approved,
            problems,
            summary,
            ..
        } => {
            let verdict = if *approved {
                "Approved."
            } else {
                "Not approved."
            };
            if problems.is_empty() {
                format!("{verdict}\n{summary}")
            } else {
                format!(
                    "{verdict}\n{summary}\nProblems:\n- {}",
                    problems.join("\n- ")
                )
            }
        }
    }
}

#[allow(clippy::large_enum_variant)] // lives for one stage, never stored
enum StageEnd {
    Output(prompts::Output, Option<Item>),
    Limit,
    Failed(String),
    Stopped,
    Timeout,
    Closed,
}

/// Sends the prompt and runs turns until the output parses. A message that does not
/// parse gets one retry in the same session.
async fn run_turns(cx: &mut Ctx, live: &mut Live, stage: AgentStage, prompt: String) -> StageEnd {
    let mut prompt = prompt;
    // What the user wrote since the last turn (while the work was committed, say) is part
    // of this stage's prompt.
    match cx.drain_cmds() {
        Some(Halt::Stop) => return StageEnd::Stopped,
        Some(Halt::Close) => return StageEnd::Closed,
        None => {}
    }
    if let Some(extra) = cx.take_queued() {
        prompt = format!("{prompt}\n\nThe user also wrote:\n{extra}");
    }
    if let Err(e) = live.session.send(prompt).await {
        return StageEnd::Failed(e.to_string());
    }
    let mut retried = false;
    loop {
        let report = drive_turn(cx, live, Some(stage), None).await;
        match report.end {
            Turn::Completed => {}
            Turn::Limit => return StageEnd::Limit,
            Turn::Failed(message) => return StageEnd::Failed(message),
            Turn::Stopped | Turn::Interrupted => return StageEnd::Stopped,
            Turn::PermissionTimeout => return StageEnd::Timeout,
            Turn::Closed => return StageEnd::Closed,
        }
        match prompts::parse(stage, &report.text) {
            Ok(out) => return StageEnd::Output(out, report.last),
            Err(reason) if !retried => {
                retried = true;
                if let Err(e) = live
                    .session
                    .send(prompts::retry_prompt(stage, &reason))
                    .await
                {
                    return StageEnd::Failed(e.to_string());
                }
            }
            Err(reason) => {
                return StageEnd::Failed(format!(
                    "The agent did not return the expected result: {reason}"
                ));
            }
        }
    }
}

async fn build_prompt(
    inner: &Inner,
    thread: &Thread,
    stage: AgentStage,
    feedback: Option<&str>,
    wt: &std::path::Path,
    compare: &str,
) -> String {
    let internal = inner.internal(&thread.id);
    let out = |s: AgentStage| internal.stages.get(&s).and_then(|r| r.output.clone());
    let research = out(AgentStage::Searching);
    let plan = thread.plan.as_ref().map(prompts::plan_text);
    let implementation = out(AgentStage::Implementation);
    let review = out(AgentStage::Review);
    let merge_base = if stage == AgentStage::Review {
        // Where the task's own commits begin: its base, not the local default branch, which
        // may be behind the remote the worktree started from.
        git::merge_base(wt, compare).await.ok().flatten()
    } else {
        None
    };
    let previous = match stage {
        AgentStage::Searching => research.clone(),
        AgentStage::Planning => plan.clone(),
        AgentStage::Implementation => implementation.clone(),
        AgentStage::Review => review.clone(),
    };
    let input = prompts::StageInput {
        title: &thread.title,
        description: &thread.description,
        research: (stage > AgentStage::Searching)
            .then_some(research.as_deref())
            .flatten(),
        plan: (stage > AgentStage::Planning)
            .then_some(plan.as_deref())
            .flatten(),
        implementation: (stage > AgentStage::Implementation)
            .then_some(implementation.as_deref())
            .flatten(),
        review: (stage == AgentStage::Implementation)
            .then_some(review.as_deref())
            .flatten(),
        previous: previous.as_deref(),
        feedback,
        round: thread.review_rounds + 1,
        merge_base: merge_base.as_deref(),
    };
    prompts::stage_prompt(stage, &input)
}

/// What an agent must leave alone while a stage runs: the refs of the default branch (all
/// stages: pushing and merging are the core's job) and, in Review, the code of the task
/// (Review may run tests, which leave untracked output, but it only reads the code). The
/// core only reports a change; undoing it is the user's call.
struct Watch {
    refs: git::BranchRefs,
    /// Only for a stage that must not change the code.
    tree: Option<git::TreeState>,
    /// The core's own fetches when this was taken: one of them moves `origin/<default>`.
    fetched: super::placement::FetchMark,
}

impl Watch {
    async fn take(
        inner: &Inner,
        project: &Project,
        default_branch: &str,
        stage: AgentStage,
        wt: &std::path::Path,
    ) -> Result<Self> {
        let fetched = inner.fetches.mark();
        let refs = git::branch_refs(&project.path, default_branch).await?;
        let tree = if stage == AgentStage::Review {
            Some(git::tree_state(wt).await?)
        } else {
            None
        };
        Ok(Self {
            refs,
            tree,
            fetched,
        })
    }

    /// The failure message when something moved since this snapshot. A snapshot that cannot
    /// be read counts as a failure too: no silent skip.
    async fn broken(
        &self,
        inner: &Inner,
        project: &Project,
        default_branch: &str,
        stage: AgentStage,
        wt: &std::path::Path,
    ) -> Option<String> {
        let after = match Self::take(inner, project, default_branch, stage, wt).await {
            Ok(after) => after,
            Err(e) => {
                return Some(format!(
                    "Could not check the repository after the stage, so it is not known \
                     whether the agent changed it: {e}"
                ));
            }
        };
        let mut problems = Vec::new();
        // `origin/<default>` moves when the core (this task's or another's) fetches it, and
        // that is not the agent. While one was running, or ran, only the local branch is a
        // witness: the agent's own pushes are refused by the git guard anyway.
        let fetch_free = self.fetched.undisturbed_until(after.fetched);
        let moves = self.refs.moves_to(&after.refs, fetch_free);
        if !moves.is_empty() {
            let moves: Vec<String> = moves.iter().map(ToString::to_string).collect();
            problems.push(format!(
                "The agent changed the default branch, which agents must never do: {}. \
                 Apex did not undo it: check the repository.",
                moves.join("; ")
            ));
        }
        if let (Some(before), Some(after)) = (&self.tree, &after.tree) {
            let change = before.changes_to(after);
            if !change.is_empty() {
                problems.push(format!(
                    "The review changed the code, but it may only read it and run tests: \
                     {change}. Apex did not undo it: check the worktree."
                ));
            }
        }
        (!problems.is_empty()).then(|| problems.join("\n"))
    }
}

async fn run_stage(cx: &mut Ctx, stage: AgentStage, mut mode: Mode) -> Flow {
    let inner = cx.inner.clone();
    let tid = cx.tid.clone();
    loop {
        let Some(thread) = inner.thread(&tid) else {
            return Flow::End;
        };
        let Ok(project) = inner.project_of(&thread) else {
            return Flow::End;
        };
        if !project.trusted {
            fail(&inner, &tid, Error::NotTrusted.to_string()).await;
            return Flow::End;
        }
        // The first stage of a task that has no worktree yet. Resume asks again.
        if thread.worktree.is_none() {
            match lacking(&inner, &project).await {
                Ok(None) => {}
                Ok(Some(missing)) => {
                    let _ = inner
                        .set_status(&tid, Status::NeedsYou, Note::NotReady { missing })
                        .await;
                    return Flow::Held;
                }
                Err(e) => {
                    fail(&inner, &tid, e.to_string()).await;
                    return Flow::End;
                }
            }
        }
        let cfg = match inner.stage_config(&thread, stage) {
            Ok(cfg) => cfg,
            Err(e) => {
                fail(&inner, &tid, e.to_string()).await;
                return Flow::End;
            }
        };
        let choice = Choice {
            project: project.id.clone(),
            primary: cfg.selection,
            reserve: cfg.reserve,
        };
        let class = if thread.worktree.is_some() {
            Class::Started
        } else {
            Class::Todo
        };
        let (sel, slot) = match acquire(cx, &choice, class).await {
            Acq::Got(sel, slot) => (sel, slot),
            Acq::Stopped => {
                let _ = inner
                    .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                    .await;
                return Flow::Held;
            }
            Acq::Closed => return Flow::Closed,
            Acq::Failed(message) => {
                fail(&inner, &tid, message).await;
                return Flow::End;
            }
        };
        let wt = match ensure_worktree(&inner, &project, &tid).await {
            Ok(wt) => wt,
            Err(e) => {
                fail(&inner, &tid, e.to_string()).await;
                return Flow::End;
            }
        };
        inner.mutate(&tid, |t| {
            t.stage = Some(Stage::from(stage));
            t.selection = sel.clone();
            t.status = Status::Running;
            t.note = Note::Starting;
        });
        inner.set_busy(&tid, true);
        if inner.save(&tid).await.is_err() {
            return Flow::End;
        }
        // The worktree may have just been made, with its base recorded.
        let Some(thread) = inner.thread(&tid) else {
            return Flow::End;
        };
        let default_branch = git::default_branch(&project.path)
            .await
            .unwrap_or_else(|_| "main".into());
        // What the task's commits are counted from.
        let compare = git::compare_ref(&project.path, thread.base.as_ref())
            .await
            .unwrap_or_else(|_| default_branch.clone());
        let record = inner
            .internal(&tid)
            .stages
            .get(&stage)
            .cloned()
            .unwrap_or_default();
        let resume = match &mode {
            Mode::Continue(_) if record.account.as_ref() == Some(&sel.account_id) => {
                record.session_id.clone()
            }
            _ => None,
        };
        let prompt = match (&mode, &resume) {
            (Mode::Continue(text), Some(_)) => prompts::continue_prompt(stage, text),
            (Mode::Continue(text), None) => {
                build_prompt(&inner, &thread, stage, Some(text), &wt, &compare).await
            }
            (Mode::Fresh { feedback }, _) => {
                build_prompt(&inner, &thread, stage, feedback.as_deref(), &wt, &compare).await
            }
        };
        let feedback = match &mode {
            Mode::Fresh { feedback } => feedback.clone(),
            Mode::Continue(text) => Some(text.clone()),
        };
        if resume.is_none() {
            let item = ItemBody::StageStart {
                stage,
                selection: sel.clone(),
            };
            if inner.add_item(&tid, item).await.is_err() {
                return Flow::End;
            }
        }
        let access = if stage.read_only() {
            Access::ReadOnly
        } else {
            Access::Sandboxed
        };
        let before = match Watch::take(&inner, &project, &default_branch, stage, &wt).await {
            Ok(before) => before,
            Err(e) => {
                fail(
                    &inner,
                    &tid,
                    format!("Could not check the repository before the stage: {e}"),
                )
                .await;
                return Flow::End;
            }
        };
        let mut live = match start_session(cx, Some(stage), &sel, access, wt.clone(), resume).await
        {
            Ok(live) => live,
            Err(e) => {
                fail(&inner, &tid, e.to_string()).await;
                return Flow::End;
            }
        };
        let _ = inner
            .set_status(&tid, Status::Running, Note::Working { activity: None })
            .await;
        let end = run_turns(cx, &mut live, stage, prompt).await;
        inner.set_busy(&tid, false);
        live.close().await;
        drop(slot);
        // Whatever way the stage ended, the agent must not have touched what is not its to
        // touch. Closing the app cuts the stage short and is not the agent's doing.
        if !matches!(end, StageEnd::Closed)
            && let Some(message) = before
                .broken(&inner, &project, &default_branch, stage, &wt)
                .await
        {
            fail(&inner, &tid, message).await;
            return Flow::Held;
        }
        let (out, last) = match end {
            StageEnd::Output(out, last) => (out, last),
            StageEnd::Limit => {
                // The stage starts over in a new session, on the reserve when there is one,
                // else once the account is back. The worktree stays as it is.
                mode = Mode::Fresh { feedback };
                continue;
            }
            StageEnd::Failed(message) => {
                fail(&inner, &tid, message).await;
                return Flow::End;
            }
            StageEnd::Stopped => {
                let _ = inner
                    .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                    .await;
                return Flow::Held;
            }
            StageEnd::Timeout => return Flow::End,
            StageEnd::Closed => return Flow::Closed,
        };
        return finish_stage(&inner, &project, &thread, stage, out, last, &wt, &compare).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish_stage(
    inner: &Inner,
    project: &Project,
    thread: &Thread,
    stage: AgentStage,
    out: prompts::Output,
    last: Option<Item>,
    wt: &std::path::Path,
    compare: &str,
) -> Flow {
    let tid = &thread.id;
    inner.mutate_internal(tid, |i| {
        i.stages.entry(stage).or_default().output = Some(stage_text(&out.parsed));
        i.resumable = None;
    });
    if inner.save_internal(tid).await.is_err() {
        return Flow::End;
    }
    // The json block is for the engine, not for the conversation.
    if let Some(mut item) = last
        && let ItemBody::Agent { text } = &item.body
        && *text != out.clean
    {
        item.body = ItemBody::Agent {
            text: out.clean.clone(),
        };
        let _ = inner.replace_item(&item).await;
    }
    let board = inner.board_for(&project.id);
    match out.parsed {
        Parsed::Research(text) => {
            inner.mutate(tid, |t| t.research = Some(text));
            let _ = inner.save(tid).await;
            Flow::Next(Step::Stage(
                AgentStage::Planning,
                Mode::Fresh { feedback: None },
            ))
        }
        Parsed::Plan(plan) => {
            inner.mutate(tid, |t| t.plan = Some(plan.clone()));
            if inner.add_item(tid, ItemBody::Plan { plan }).await.is_err() {
                return Flow::End;
            }
            if board.as_ref().is_none_or(|b| b.approve_plan) {
                let _ = inner
                    .set_status(tid, Status::NeedsYou, Note::PlanReady)
                    .await;
                Flow::End
            } else {
                Flow::Next(Step::Stage(
                    AgentStage::Implementation,
                    Mode::Fresh { feedback: None },
                ))
            }
        }
        Parsed::Implementation { commit_message, .. } => {
            match git::commit_all(wt, &commit_message).await {
                Ok(CommitOutcome::Committed { .. }) => {}
                Ok(CommitOutcome::NothingToCommit) => match git::commits_ahead(wt, compare).await {
                    Ok(n) if n > 0 => {}
                    Ok(_) => {
                        fail(
                            inner,
                            tid,
                            "The implementation changed nothing: there is nothing to commit and the branch has no commits of its own.".into(),
                        )
                        .await;
                        return Flow::End;
                    }
                    Err(e) => {
                        fail(inner, tid, e.to_string()).await;
                        return Flow::End;
                    }
                },
                Err(e) => {
                    fail(inner, tid, e.to_string()).await;
                    return Flow::End;
                }
            }
            Flow::Next(Step::Stage(
                AgentStage::Review,
                Mode::Fresh { feedback: None },
            ))
        }
        Parsed::Review {
            approved,
            problems,
            manual_checks,
            summary,
        } => {
            let verdict = if approved {
                ReviewVerdict::Approved
            } else {
                ReviewVerdict::Rejected
            };
            inner.mutate(tid, |t| {
                t.review = Some(ReviewReport {
                    verdict,
                    summary: summary.clone(),
                    problems: problems.clone(),
                    manual_checks,
                });
            });
            // A rejection saves with its new status; an approval goes on to publish, which
            // may take a while: the verdict is on disk before that.
            let _ = inner.save(tid).await;
            if approved {
                return Flow::Next(Step::Publish { anyway: false });
            }
            let max = board.map_or(3, |b| b.max_rounds);
            let rounds = thread.review_rounds;
            if rounds >= max {
                let _ = inner
                    .set_status(tid, Status::NeedsYou, Note::TooManyRounds { rounds })
                    .await;
                return Flow::End;
            }
            let round = rounds + 1;
            inner.mutate(tid, |t| t.review_rounds = round);
            let _ = inner
                .set_status(tid, Status::Queued, Note::ReturnedByReview { round })
                .await;
            let mut feedback = summary;
            if problems.is_empty() {
                feedback.push_str("\nThe review did not approve the change.");
            } else {
                feedback.push_str("\nProblems:\n- ");
                feedback.push_str(&problems.join("\n- "));
            }
            Flow::Next(Step::Stage(
                AgentStage::Implementation,
                Mode::Fresh {
                    feedback: Some(feedback),
                },
            ))
        }
    }
}

/// Pushes the branch and opens the PR, or updates the one that exists. A failure leaves
/// the task in Done with the reason; resuming it tries again.
async fn publish(cx: &mut Ctx, anyway: bool) -> Flow {
    let inner = cx.inner.clone();
    let tid = cx.tid.clone();
    let Some(thread) = inner.thread(&tid) else {
        return Flow::End;
    };
    let Ok(project) = inner.project_of(&thread) else {
        return Flow::End;
    };
    let (Some(wt), Some(branch)) = (thread.worktree.clone(), thread.branch.clone()) else {
        fail(&inner, &tid, "The task has no worktree to publish.".into()).await;
        return Flow::End;
    };
    inner.mutate(&tid, |t| {
        t.stage = Some(Stage::Done);
        t.status = Status::Running;
        t.note = Note::Working { activity: None };
        if anyway && let Some(review) = t.review.as_mut() {
            review.verdict = ReviewVerdict::ApprovedAnyway;
        }
    });
    inner.set_busy(&tid, true);
    let _ = inner.save(&tid).await;
    // What the PR says about the review: read after the verdict above, and kept by the task,
    // so publishing again after a failure says the same.
    let report = inner.thread(&tid).and_then(|t| t.review);
    // Stop and close cut the push or the PR short: dropping the future kills git or gh with
    // all it started. What the user writes meanwhile waits for the end.
    let mut work = Box::pin(async {
        git::push(&wt, &branch).await?;
        let gh = inner.st().settings.program_paths.get("gh").cloned();
        let base = git::default_branch(&project.path).await?;
        let existing = thread
            .pr
            .as_ref()
            .filter(|p| matches!(p.state, PrState::Open | PrState::Draft))
            .map(|p| p.number);
        let mut pr = match existing {
            Some(number) => git::view_pr(gh.as_deref(), &wt, number).await?,
            None => {
                let internal = inner.internal(&tid);
                let out = |s: AgentStage| {
                    internal
                        .stages
                        .get(&s)
                        .and_then(|r| r.output.clone())
                        .unwrap_or_default()
                };
                let body = prompts::pr_body(
                    thread.plan.as_ref(),
                    &out(AgentStage::Implementation),
                    &out(AgentStage::Review),
                    report.as_ref(),
                );
                let draft = inner.board_for(&project.id).is_some_and(|b| b.draft_pr);
                git::create_pr(gh.as_deref(), &wt, &thread.title, &body, &base, draft).await?
            }
        };
        let internal = inner.internal(&tid);
        if let Some(rec) = internal.stages.get(&AgentStage::Review) {
            pr.reviewed_by = rec
                .account
                .as_ref()
                .and_then(|a| inner.account(a))
                .map(|a| a.provider);
            pr.review_summary = rec.output.clone();
        }
        Ok::<_, Error>(pr)
    });
    let outcome = loop {
        tokio::select! {
            result = &mut work => break Ok(result),
            cmd = cx.cmds.recv() => match cmd {
                None | Some(RunCmd::Close) => break Err(Halt::Close),
                Some(RunCmd::Stop) => break Err(Halt::Stop),
                Some(RunCmd::Send(text)) => cx.queued.push(text),
                Some(RunCmd::Answer(_, _, reply)) => {
                    let _ = reply.send(Err(Error::NotFound("permission request")));
                }
            },
        }
    };
    drop(work);
    let result = match outcome {
        Ok(result) => result,
        Err(Halt::Close) => return Flow::Closed,
        Err(Halt::Stop) => {
            inner.set_busy(&tid, false);
            let _ = inner
                .set_status(&tid, Status::NeedsYou, Note::StoppedByUser)
                .await;
            return Flow::Held;
        }
    };
    inner.set_busy(&tid, false);
    match result {
        Ok(pr) => {
            let number = pr.number;
            inner.mutate(&tid, |t| {
                t.pr = Some(pr);
                t.status = Status::NeedsYou;
                t.note = Note::PrOpen { number };
            });
            let _ = inner.save(&tid).await;
        }
        Err(e) => fail(&inner, &tid, e.to_string()).await,
    }
    Flow::End
}
