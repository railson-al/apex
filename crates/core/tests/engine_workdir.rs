#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Where a thread may work: a loose thread in the project folder, a task only in its own
//! worktree. A task that has none (not started, or the folder is gone) never falls back to
//! the user's checkout.

mod engine_support;

use std::path::Path;

use apex_core::error::Error;
use apex_core::model::*;
use engine_support::*;

fn board(account: &Account) -> BoardConfig {
    let stage = |model: &str| StageConfig {
        selection: selection(account, model),
        reserve: None,
    };
    BoardConfig {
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
    }
}

/// Everything `commit` could change in the user's checkout.
fn state_of(repo: &Path) -> (String, String, String) {
    (
        common::git(repo, &["rev-parse", "HEAD"]),
        common::git(repo, &["status", "--porcelain=v1", "--untracked-files=all"]),
        ["README.md", "notes.txt", "staged.txt"]
            .iter()
            .map(|f| std::fs::read_to_string(repo.join(f)).unwrap_or_default())
            .collect::<String>(),
    )
}

/// The user is in the middle of their own work: a change, a new file and a staged one.
fn make_dirty(repo: &Path) {
    std::fs::write(repo.join("README.md"), "hello\nmy own edit\n").unwrap();
    std::fs::write(repo.join("notes.txt"), "not for the task\n").unwrap();
    std::fs::write(repo.join("staged.txt"), "staged by me\n").unwrap();
    common::git(repo, &["add", "staged.txt"]);
}

struct Setup {
    h: Harness,
    project: Project,
    repo: tempfile::TempDir,
    _origin: tempfile::TempDir,
}

async fn setup() -> Setup {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board(&account)))
        .await
        .unwrap();
    let (project, repo, origin) = h.project().await;
    Setup {
        h,
        project,
        repo,
        _origin: origin,
    }
}

async fn backlog_task(s: &Setup) -> Thread {
    s.h.engine
        .create_task(NewTask {
            project_id: s.project.id.clone(),
            title: "Not started".into(),
            description: String::new(),
            stage_models: Default::default(),
            queue: false,
        })
        .await
        .unwrap()
}

/// A task whose plan is waiting: its worktree exists.
async fn planned_task(s: &mut Setup) -> Thread {
    let task =
        s.h.engine
            .create_task(NewTask {
                project_id: s.project.id.clone(),
                title: "Add out file".into(),
                description: happy_script().build(),
                stage_models: Default::default(),
                queue: true,
            })
            .await
            .unwrap();
    s.h.until_note(&task.id, Note::PlanReady).await
}

fn invalid<T: std::fmt::Debug>(result: apex_core::error::Result<T>) -> String {
    match result {
        Err(Error::Invalid(message)) => message,
        other => panic!("expected Error::Invalid, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_has_not_started_cannot_commit_in_the_users_checkout() {
    let s = setup().await;
    make_dirty(s.repo.path());
    let before = state_of(s.repo.path());
    let task = backlog_task(&s).await;
    assert!(task.worktree.is_none());
    let message = invalid(s.h.engine.commit(task.id.clone(), "mine now".into()).await);
    assert!(message.contains("worktree"), "{message}");
    assert_eq!(state_of(s.repo.path()), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_whose_worktree_folder_is_gone_cannot_commit_in_the_users_checkout() {
    let mut s = setup().await;
    let task = planned_task(&mut s).await;
    let worktree = task.worktree.clone().unwrap();
    std::fs::remove_dir_all(&worktree).unwrap();
    make_dirty(s.repo.path());
    let before = state_of(s.repo.path());
    invalid(s.h.engine.commit(task.id.clone(), "mine now".into()).await);
    assert_eq!(state_of(s.repo.path()), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_without_a_worktree_has_no_terminal() {
    let s = setup().await;
    let task = backlog_task(&s).await;
    invalid(s.h.engine.terminal_open(task.id.clone(), 80, 24).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_without_a_worktree_does_not_show_the_users_changes_as_its_own() {
    let s = setup().await;
    make_dirty(s.repo.path());
    let task = backlog_task(&s).await;
    let status = s.h.engine.git_status(task.id.clone()).await.unwrap();
    assert!(status.files.is_empty(), "{status:?}");
    invalid(
        s.h.engine
            .file_diff(task.id.clone(), "README.md".into())
            .await,
    );
    invalid(
        s.h.engine
            .pr_file_diff(task.id.clone(), "README.md".into())
            .await,
    );
    // The files of the project are still there to look at, without the user's marks.
    let entries =
        s.h.engine
            .list_dir(task.id.clone(), String::new())
            .await
            .unwrap();
    assert!(entries.iter().any(|e| e.name == "README.md"));
    assert!(entries.iter().all(|e| e.change.is_none()), "{entries:?}");
    // Nothing is watched for it.
    s.h.engine.open_thread(Some(task.id.clone())).await.unwrap();
    s.h.engine.open_thread(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_with_a_worktree_and_a_loose_thread_still_commit_where_they_work() {
    let mut s = setup().await;
    let task = planned_task(&mut s).await;
    let worktree = task.worktree.clone().unwrap();
    std::fs::write(worktree.join("extra.txt"), "x").unwrap();
    s.h.engine
        .commit(task.id.clone(), "add extra".into())
        .await
        .unwrap();
    let log = common::git(&worktree, &["log", "--format=%s", "-1"]);
    assert_eq!(log.trim(), "add extra");
    assert_eq!(
        common::git(s.repo.path(), &["log", "--format=%s", "-1"]).trim(),
        "first"
    );

    // A loose thread works in the project folder, on purpose.
    let account = s.h.account(Provider::Claude, "Other").await;
    let loose =
        s.h.new_thread(&s.project, &account, "sonnet", "[[say:hi]]")
            .await;
    s.h.until_note(&loose.id, Note::Answered).await;
    std::fs::write(s.repo.path().join("mine.txt"), "x").unwrap();
    s.h.engine
        .commit(loose.id.clone(), "in the project".into())
        .await
        .unwrap();
    assert_eq!(
        common::git(s.repo.path(), &["log", "--format=%s", "-1"]).trim(),
        "in the project"
    );
}
