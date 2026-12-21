#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Messages and Stop while a task's pipeline is committing, pushing or opening the PR.
//!
//! A git hook of the project holds the operation: it tells the test it started through one
//! FIFO and waits for the test to release it through another, so nothing here sleeps.

mod engine_support;

use std::path::Path;

use apex_core::model::*;
use engine_support::*;
use tempfile::TempDir;

fn board(main: &Account) -> BoardConfig {
    BoardConfig {
        stages: [
            (AgentStage::Searching, "sonnet"),
            (AgentStage::Planning, "opus"),
            (AgentStage::Implementation, "sonnet"),
            (AgentStage::Review, "sonnet"),
        ]
        .into_iter()
        .map(|(stage, model)| {
            (
                stage,
                StageConfig {
                    selection: selection(main, model),
                    reserve: None,
                },
            )
        })
        .collect(),
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    }
}

async fn start(h: &mut Harness, project: &Project, script: Script) -> Thread {
    h.engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "Add out file".into(),
            description: script.build(),
            stage_models: Default::default(),
            queue: true,
        })
        .await
        .unwrap()
}

async fn setup(h: &mut Harness) -> (Project, TempDir, TempDir) {
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board(&main)))
        .await
        .unwrap();
    h.project().await
}

/// A hook that blocks the first time it runs.
struct Gate {
    started: Fifo,
    release: Fifo,
    /// Held open by the hook while it waits: a reader of it sees the end once the hook and
    /// everything it started are dead.
    alive: Fifo,
    _dir: TempDir,
}

impl Gate {
    fn install(repo: &Path, hook: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let (started, release, alive) = (Fifo::new(), Fifo::new(), Fifo::new());
        let script = format!(
            "#!/bin/sh\nFLAG='{flag}'\n[ -e \"$FLAG\" ] && exit 0\n: > \"$FLAG\"\n\
             exec 3> '{alive}'\necho started > '{started}'\nread line < '{release}'\nexit 0\n",
            flag = dir.path().join("flag").display(),
            started = started.path.display(),
            release = release.path.display(),
            alive = alive.path.display(),
        );
        let path = dir.path().join(hook);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        common::git(
            repo,
            &["config", "core.hooksPath", dir.path().to_str().unwrap()],
        );
        Self {
            started,
            release,
            alive,
            _dir: dir,
        }
    }

    /// Resolves once the hook, and what it started, is dead. Call before the hook runs: the
    /// hook waits for a reader.
    fn dead(&self) -> tokio::task::JoinHandle<()> {
        self.alive.reader()
    }

    /// Resolves when the hook has started. Call before the hook can run.
    fn started(&self) -> tokio::task::JoinHandle<()> {
        self.started.reader()
    }

    async fn release(&self) {
        let path = self.release.path.clone();
        tokio::task::spawn_blocking(move || std::fs::write(path, "go\n").unwrap())
            .await
            .unwrap();
    }
}

fn user_texts(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::User { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn stage_starts(items: &[Item], wanted: AgentStage) -> usize {
    items
        .iter()
        .filter(|i| matches!(&i.body, ItemBody::StageStart { stage, .. } if *stage == wanted))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_pr_is_published_goes_on_as_feedback() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let gate = Gate::install(repo.path(), "pre-push");
    let hook_started = gate.started();
    let _dead = gate.dead();
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    // The last turn is over; the core is pushing. The user still sees their message land.
    let late = format!("[[say:late message seen]]{}", json_block(IMPL));
    h.engine
        .send_message(task.id.clone(), late.clone())
        .await
        .unwrap();
    gate.release().await;
    h.until_items(&task.id, |i| {
        has_agent_text(i, "late message seen").then_some(())
    })
    .await;
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.stage, Some(Stage::Done));
    let items = h.items(&task.id).await;
    assert_eq!(user_texts(&items), [late]);
    // Back to Implementation as feedback, then Review and the PR again.
    assert_eq!(stage_starts(&items, AgentStage::Implementation), 2);
    assert_eq!(stage_starts(&items, AgentStage::Review), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_work_is_committed_reaches_the_next_stage() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let gate = Gate::install(repo.path(), "pre-commit");
    let hook_started = gate.started();
    let _dead = gate.dead();
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    let late = format!("[[say:late message seen]]{}", json_block(APPROVED));
    h.engine
        .send_message(task.id.clone(), late.clone())
        .await
        .unwrap();
    gate.release().await;
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    let items = h.items(&task.id).await;
    // The Review agent was told: its stage starts before the reply, and nothing restarted.
    let review = items
        .iter()
        .position(|i| {
            matches!(
                &i.body,
                ItemBody::StageStart {
                    stage: AgentStage::Review,
                    ..
                }
            )
        })
        .unwrap();
    let seen = items
        .iter()
        .position(
            |i| matches!(&i.body, ItemBody::Agent { text } if text.contains("late message seen")),
        )
        .expect("the review never saw the message");
    assert!(seen > review);
    assert_eq!(user_texts(&items), [late]);
    assert_eq!(stage_starts(&items, AgentStage::Implementation), 1);
}

const PROMPTLY: std::time::Duration = std::time::Duration::from_secs(5);

#[tokio::test(flavor = "multi_thread")]
async fn stopping_during_the_push_ends_it_at_once_and_resume_publishes() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let gate = Gate::install(repo.path(), "pre-push");
    let (hook_started, dead) = (gate.started(), gate.dead());
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    // A message that is still waiting when the user stops does not restart anything.
    let late = format!("[[say:late message seen]]{}", json_block(IMPL));
    h.engine
        .send_message(task.id.clone(), late.clone())
        .await
        .unwrap();
    tokio::time::timeout(PROMPTLY, h.engine.stop_thread(task.id.clone()))
        .await
        .expect("stopping during the push took too long")
        .unwrap();
    // The push and its hook are gone.
    closed(dead).await;
    let stopped = h.thread(&task.id).await;
    assert_eq!(stopped.status, Status::NeedsYou);
    assert_eq!(stopped.note, Note::StoppedByUser);
    assert_eq!(stopped.stage, Some(Stage::Done));
    assert!(stopped.pr.is_none());
    assert_eq!(h.engine.running_agents(), 0);
    let items = h.items(&task.id).await;
    assert_eq!(user_texts(&items), [late]);
    assert_eq!(stage_starts(&items, AgentStage::Implementation), 1);
    // Resuming publishes, and the same commit goes out.
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.pr.unwrap().number, 7);
    let log = common::git(
        &task.worktree.unwrap(),
        &["log", "--format=%s", "main..HEAD"],
    );
    assert_eq!(log.trim(), "feat: add out.txt");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_during_the_commit_lets_git_finish_then_stops_before_the_next_stage() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let gate = Gate::install(repo.path(), "pre-commit");
    let hook_started = gate.started();
    let _dead = gate.dead();
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    // `join!` polls in order: the stop is queued before the hook is released.
    let (stopped, ()) = tokio::join!(h.engine.stop_thread(task.id.clone()), gate.release());
    stopped.unwrap();
    let task = h.thread(&task.id).await;
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.note, Note::StoppedByUser);
    assert_eq!(task.stage, Some(Stage::Implementation));
    // Git was not cut: the commit is there and nothing is left locked.
    let worktree = task.worktree.unwrap();
    let log = common::git(&worktree, &["log", "--format=%s", "main..HEAD"]);
    assert_eq!(log.trim(), "feat: add out.txt");
    let lock = common::git(&worktree, &["rev-parse", "--git-path", "index.lock"]);
    assert!(!worktree.join(lock.trim()).exists());
    // The Review never started.
    let items = h.items(&task.id).await;
    assert_eq!(stage_starts(&items, AgentStage::Review), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_has_to_be_aborted_leaves_the_task_stopped_and_unlocked() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    // The commit hangs in its hook: git is let finish, so the stop is not answered and
    // the run is aborted after its grace period.
    let gate = Gate::install(repo.path(), "pre-commit");
    let (hook_started, dead) = (gate.started(), gate.dead());
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    // A git that was killed in the middle of writing the index leaves its lock behind.
    let worktree = h.thread(&task.id).await.worktree.unwrap();
    let lock =
        worktree.join(common::git(&worktree, &["rev-parse", "--git-path", "index.lock"]).trim());
    std::fs::write(&lock, "").unwrap();
    h.engine.stop_thread(task.id.clone()).await.unwrap();
    closed(dead).await;
    let task = h.thread(&task.id).await;
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.note, Note::StoppedByUser);
    assert_eq!(h.engine.running_agents(), 0);
    assert!(!lock.exists(), "the stale index.lock is still there");
    // The next commit works.
    let outcome = apex_core::git::commit_all(&worktree, "feat: again").await;
    assert!(outcome.is_ok(), "{outcome:?}");
    // The database says it is not running either: a restart does not call it interrupted.
    h.engine.shutdown().await;
    h.reopen(|_| {}).await;
    assert_eq!(h.thread(&task.id).await.note, Note::StoppedByUser);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_interrupted_while_publishing_can_publish_again() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let gate = Gate::install(repo.path(), "pre-push");
    let (hook_started, _dead) = (gate.started(), gate.dead());
    let task = start(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    closed(hook_started).await;
    h.engine.shutdown().await;
    h.reopen(|_| {}).await;
    let task = h.thread(&task.id).await;
    assert_eq!(task.note, Note::Interrupted);
    assert_eq!(task.stage, Some(Stage::Done));
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.pr.unwrap().number, 7);
}
