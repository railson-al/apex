#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Operations on one thread are serialised by its gate: removing a project, wiping the data
//! and cleaning worktrees must wait for it, and nothing may start in a project that is going
//! away.
//!
//! The gate is held by `pr_refresh` while a wrapper around the fake `gh` waits on a FIFO, so
//! the interleavings are exact. "Still waiting" is asserted with a short real-time timeout:
//! it cannot fail on correct code (the operation really is stuck behind the gate), and
//! incorrect code finishes within a few milliseconds.

mod engine_support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use apex_core::engine::Engine;
use apex_core::error::Error;
use apex_core::model::*;
use engine_support::*;
use tempfile::TempDir;
use tokio::task::JoinHandle;

/// A `gh` that stops at its next `pr view` once armed, until the test lets it go.
struct Hold {
    dir: TempDir,
    gh: PathBuf,
}

const WRAPPER: &str = r#"#!/bin/sh
D="$(dirname "$0")"
if [ -f "$D/armed" ] && [ "$1 $2" = "pr view" ]; then
  rm -f "$D/armed"
  echo started > "$D/started"
  cat "$D/release" > /dev/null
fi
exec "$(cat "$D/real")" "$@"
"#;

/// Opening a FIFO read-write never blocks; closing it again lets whoever waits on the
/// other end through, so a failed test does not leave a blocked process behind.
fn unblock(path: &Path) {
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path);
}

impl Hold {
    fn install(real_gh: &Path) -> Self {
        let dir = TempDir::new().unwrap();
        let gh = dir.path().join("gh");
        std::fs::write(&gh, WRAPPER).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("real"), real_gh.to_str().unwrap()).unwrap();
        for name in ["started", "release"] {
            let status = std::process::Command::new("mkfifo")
                .arg(dir.path().join(name))
                .status()
                .unwrap();
            assert!(status.success());
        }
        Self { dir, gh }
    }

    fn arm(&self) {
        std::fs::write(self.dir.path().join("armed"), "").unwrap();
    }

    /// Returns once the wrapper stopped (the operation that called it holds its gate now).
    async fn started(&self) {
        let path = self.dir.path().join("started");
        tokio::task::spawn_blocking(move || std::fs::read_to_string(path).unwrap())
            .await
            .unwrap();
    }

    async fn release(&self) {
        let path = self.dir.path().join("release");
        tokio::task::spawn_blocking(move || {
            drop(std::fs::OpenOptions::new().write(true).open(path).unwrap());
        })
        .await
        .unwrap();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        unblock(&self.dir.path().join("started"));
        unblock(&self.dir.path().join("release"));
    }
}

struct Scene {
    h: Harness,
    project: Project,
    account: Account,
    task: Thread,
    hold: Hold,
    _repo: TempDir,
    _origin: TempDir,
}

/// A project with a task that has an open PR, and a `gh` that can be made to wait.
async fn scene() -> Scene {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let stage = |model: &str| StageConfig {
        selection: selection(&account, model),
        reserve: None,
    };
    let board = BoardConfig {
        stages: [
            (AgentStage::Searching, stage("sonnet")),
            (AgentStage::Planning, stage("opus")),
            (AgentStage::Implementation, stage("sonnet")),
            (AgentStage::Review, stage("sonnet")),
        ]
        .into_iter()
        .collect(),
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    };
    h.engine.update_board(None, Some(board)).await.unwrap();
    let (project, repo, origin) = h.project().await;
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "Add out file".into(),
            description: happy_script().build(),
            stage_models: Default::default(),
            queue: true,
        })
        .await
        .unwrap();
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    let hold = Hold::install(&h.bins.gh);
    let mut settings = settings_with(&h.bins);
    settings.program_paths.insert("gh".into(), hold.gh.clone());
    h.engine.update_settings(settings).await.unwrap();
    Scene {
        h,
        project,
        account,
        task,
        hold,
        _repo: repo,
        _origin: origin,
    }
}

impl Scene {
    /// Starts `pr_refresh` on the task and returns once it holds the gate.
    async fn hold_gate(&self) -> JoinHandle<apex_core::error::Result<Option<PullRequest>>> {
        self.hold.arm();
        let (engine, id) = (self.h.engine.clone(), self.task.id.clone());
        let refresh = tokio::spawn(async move { engine.pr_refresh(id).await });
        self.hold.started().await;
        refresh
    }
}

/// Never finishes in time: `handle` is still waiting after a moment.
async fn still_waiting<T>(handle: &mut JoinHandle<T>) -> bool {
    tokio::time::timeout(Duration::from_millis(300), handle)
        .await
        .is_err()
}

/// Polls `fut` once, which runs it up to its first real wait, then lets it go on in the
/// background. Whatever it does before that (and the order it queues on a gate) is exact.
async fn start<T: Send + 'static>(
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> JoinHandle<T> {
    let mut fut = Box::pin(fut);
    tokio::select! {
        biased;
        _ = &mut fut => panic!("the operation finished at once"),
        () = std::future::ready(()) => {}
    }
    tokio::spawn(fut)
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_project_waits_for_the_gates_of_its_threads() {
    let s = scene().await;
    let refresh = s.hold_gate().await;
    let (engine, pid, tid) = (s.h.engine.clone(), s.project.id.clone(), s.task.id.clone());
    // Queued behind the removal: it must find the thread gone, not start an agent.
    let mut remove = start({
        let engine = engine.clone();
        async move { engine.remove_project(pid).await }
    })
    .await;
    let late = start({
        let engine = engine.clone();
        async move { engine.send_message(tid, "one more thing".into()).await }
    })
    .await;
    assert!(
        still_waiting(&mut remove).await,
        "remove_project finished while a thread's gate was held"
    );
    s.hold.release().await;
    refresh.await.unwrap().unwrap();
    remove.await.unwrap().unwrap();
    assert!(matches!(
        late.await.unwrap(),
        Err(Error::NotFound("thread"))
    ));
    let snap = s.h.engine.snapshot().await.unwrap();
    assert!(snap.projects.is_empty() && snap.threads.is_empty());
    assert_eq!(s.h.engine.running_agents(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_all_data_waits_for_the_gates_of_all_threads() {
    let s = scene().await;
    let refresh = s.hold_gate().await;
    let (engine, tid) = (s.h.engine.clone(), s.task.id.clone());
    let mut wipe = start({
        let engine = engine.clone();
        async move { engine.delete_all_data().await }
    })
    .await;
    let late = start({
        let engine = engine.clone();
        async move { engine.send_message(tid, "one more thing".into()).await }
    })
    .await;
    assert!(
        still_waiting(&mut wipe).await,
        "delete_all_data finished while a thread's gate was held"
    );
    s.hold.release().await;
    refresh.await.unwrap().unwrap();
    wipe.await.unwrap().unwrap();
    assert!(matches!(
        late.await.unwrap(),
        Err(Error::NotFound("thread"))
    ));
    let snap = s.h.engine.snapshot().await.unwrap();
    assert!(snap.projects.is_empty() && snap.threads.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cleaning_worktrees_looks_again_once_it_has_the_gate() {
    let s = scene().await;
    let worktree = s.task.worktree.clone().unwrap();
    // Merged on GitHub with a stray file: the worktree is kept.
    std::fs::write(worktree.join("scratch.txt"), "mine").unwrap();
    s.h.bins.gh_set("pr-state", "MERGED");
    s.h.engine.pr_refresh(s.task.id.clone()).await.unwrap();
    let kept = s.h.thread(&s.task.id).await;
    assert_eq!(kept.pr.as_ref().unwrap().state, PrState::Merged);
    assert!(kept.worktree.is_some());
    // The file goes away, and while a refresh is reading the PR it turns out not to be
    // merged after all: the list `clean_worktrees` made first is out of date.
    std::fs::remove_file(worktree.join("scratch.txt")).unwrap();
    s.h.bins.gh_set("pr-state", "OPEN");
    let refresh = s.hold_gate().await;
    let engine = s.h.engine.clone();
    let mut clean = tokio::spawn(async move { engine.clean_worktrees().await });
    assert!(
        still_waiting(&mut clean).await,
        "clean_worktrees finished while the thread's gate was held"
    );
    s.hold.release().await;
    refresh.await.unwrap().unwrap();
    clean.await.unwrap().unwrap();
    assert!(
        worktree.exists(),
        "the worktree of a PR that is not merged was removed"
    );
    assert_eq!(s.h.thread(&s.task.id).await.worktree, Some(worktree));
}

async fn creators_are_refused(wipe: bool) {
    let s = scene().await;
    let refresh = s.hold_gate().await;
    let engine = s.h.engine.clone();
    let pid = s.project.id.clone();
    let going = start(async move {
        if wipe {
            engine.delete_all_data().await
        } else {
            engine.remove_project(pid).await
        }
    })
    .await;
    let task =
        s.h.engine
            .create_task(NewTask {
                project_id: s.project.id.clone(),
                title: "Too late".into(),
                description: String::new(),
                stage_models: Default::default(),
                queue: false,
            })
            .await;
    assert!(
        matches!(task, Err(Error::NotFound("project"))),
        "a task was created in a project that is being removed: {task:?}"
    );
    let chat =
        s.h.engine
            .create_thread(NewThread {
                project_id: s.project.id.clone(),
                selection: selection(&s.account, "sonnet"),
                permission: Permission::Ask,
                text: String::new(),
                workspace: Workspace::Current { branch: None },
            })
            .await;
    assert!(
        matches!(chat, Err(Error::NotFound("project"))),
        "a thread was created in a project that is being removed: {chat:?}"
    );
    s.hold.release().await;
    refresh.await.unwrap().unwrap();
    going.await.unwrap().unwrap();
    let snap = s.h.engine.snapshot().await.unwrap();
    assert!(snap.threads.is_empty(), "{:?}", snap.threads);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_created_in_a_project_that_is_being_removed() {
    creators_are_refused(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_created_while_all_data_is_being_deleted() {
    creators_are_refused(true).await;
}

/// `create_task` starts the run under the gate, like `create_thread`: whatever the user
/// does to the new task next waits until the run exists, so a stop cannot be lost. The
/// window is a few hundred microseconds wide and cannot be held open from outside, so this
/// guards the outcome but also passed before the fix.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_is_started_under_its_gate() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let stage = |model: &str| StageConfig {
        selection: selection(&account, model),
        reserve: None,
    };
    let board = BoardConfig {
        stages: [
            (AgentStage::Searching, stage("sonnet")),
            (AgentStage::Planning, stage("opus")),
            (AgentStage::Implementation, stage("sonnet")),
            (AgentStage::Review, stage("sonnet")),
        ]
        .into_iter()
        .collect(),
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    };
    h.engine.update_board(None, Some(board)).await.unwrap();
    let (project, _repo, _origin) = h.project().await;
    // The moment the task is visible, somebody stops it.
    let mut rx = h.engine.subscribe();
    let engine: Engine = h.engine.clone();
    let stopper = tokio::spawn(async move {
        loop {
            if let Ok(Event::Thread { thread }) = rx.recv().await
                && thread.stage == Some(Stage::Todo)
            {
                return engine.stop_thread(thread.id).await;
            }
        }
    });
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "Hang around".into(),
            description: "[[hang]]".into(),
            stage_models: Default::default(),
            queue: true,
        })
        .await
        .unwrap();
    stopper.await.unwrap().unwrap();
    let task = h
        .until_thread(&task.id, |t| t.note == Note::StoppedByUser)
        .await;
    assert_eq!(task.status, Status::NeedsYou);
    // Nothing started after the stop.
    assert_eq!(h.engine.running_agents(), 0);
    assert_ne!(h.thread(&task.id).await.status, Status::Running);
}

/// A commit made while the thread's worktree is being taken away would write into a
/// folder that is going: it waits for the gate like every other operation.
#[tokio::test(flavor = "multi_thread")]
async fn committing_waits_for_the_gate_of_the_thread() {
    let s = scene().await;
    let worktree = s.task.worktree.clone().unwrap();
    std::fs::write(worktree.join("extra.txt"), "x").unwrap();
    let refresh = s.hold_gate().await;
    let (engine, tid) = (s.h.engine.clone(), s.task.id.clone());
    let mut commit = tokio::spawn(async move { engine.commit(tid, "add extra".into()).await });
    assert!(
        still_waiting(&mut commit).await,
        "commit finished while the thread's gate was held"
    );
    s.hold.release().await;
    refresh.await.unwrap().unwrap();
    commit.await.unwrap().unwrap();
}
