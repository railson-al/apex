#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What the core checks around a stage: the default branch never moves, and Review only
//! reads (it may run tests, so untracked build output is fine).

mod engine_support;

use std::path::Path;

use apex_core::model::*;
use engine_support::*;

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

/// A project on one Claude account for every stage.
async fn setup(h: &mut Harness) -> (Project, tempfile::TempDir, tempfile::TempDir) {
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board(&main)))
        .await
        .unwrap();
    h.project().await
}

fn until_implementation(extra: &str) -> Script {
    Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!("[[write:out.txt:hello\n]]{extra}{}", json_block(IMPL)),
        )
}

/// A commit that is not on any branch, to move a ref to.
fn stray_commit(repo: &Path) -> String {
    common::git(
        repo,
        &["commit-tree", "-p", "HEAD", "-m", "stray", "HEAD^{tree}"],
    )
    .trim()
    .to_owned()
}

async fn failure_of(h: &mut Harness, id: &ThreadId) -> String {
    let task = h.until_thread(id, |t| t.status == Status::Failed).await;
    match task.note {
        Note::Failed { message } => message,
        other => panic!("not a failure note: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_moves_the_local_default_branch_fails_its_stage() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let stray = stray_commit(repo.path());
    let main_before = common::git(repo.path(), &["rev-parse", "main"]);
    let git_dir = repo.path().join(".git");
    let moves = format!(
        "[[write:{}:{stray}\n]]",
        git_dir.join("refs/heads/main").display()
    );
    let task = start(
        &mut h,
        &project,
        until_implementation(&moves).stage("review", &json_block(APPROVED)),
    )
    .await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let message = failure_of(&mut h, &task.id).await;
    assert!(
        message.contains("refs/heads/main")
            && message.contains(&main_before.trim()[..7])
            && message.contains(&stray[..7]),
        "{message}"
    );
    // The core reports; it does not put the ref back, and it did not commit the work.
    assert_eq!(
        common::git(repo.path(), &["rev-parse", "main"]).trim(),
        stray
    );
    let task = h.thread(&task.id).await;
    assert_eq!(task.stage, Some(Stage::Implementation));
    let log = common::git(&task.worktree.unwrap(), &["log", "--format=%s", "-3"]);
    assert!(!log.contains("feat: add out.txt"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_moves_the_remote_tracking_branch_fails_its_stage() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let stray = stray_commit(repo.path());
    let git_dir = repo.path().join(".git");
    let moves = format!(
        "[[write:{}:{stray}\n]]",
        git_dir.join("refs/remotes/origin/main").display()
    );
    let task = start(
        &mut h,
        &project,
        until_implementation(&moves).stage("review", &json_block(APPROVED)),
    )
    .await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let message = failure_of(&mut h, &task.id).await;
    assert!(
        message.contains("refs/remotes/origin/main") && message.contains(&stray[..7]),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_creates_the_remote_tracking_branch_fails_its_stage() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    // The core's own fetch (the default base) would make the ref before the stage starts; this
    // test is about a ref that did not exist at all.
    h.engine
        .update_settings(Settings {
            worktree_base: WorktreeBase::LocalDefault,
            ..settings_with(&h.bins)
        })
        .await
        .unwrap();
    // Created, not moved: the ref did not exist before the stage.
    common::git(
        repo.path(),
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let stray = stray_commit(repo.path());
    let git_dir = repo.path().join(".git");
    let moves = format!(
        "[[write:{}:{stray}\n]]",
        git_dir.join("refs/remotes/origin/main").display()
    );
    let task = start(
        &mut h,
        &project,
        until_implementation(&moves).stage("review", &json_block(APPROVED)),
    )
    .await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let message = failure_of(&mut h, &task.id).await;
    assert!(
        message.contains("refs/remotes/origin/main") && message.contains("nothing"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_edits_a_tracked_file_fails_and_names_it() {
    let mut h = Harness::new().await;
    let (project, _repo, _origin) = setup(&mut h).await;
    let script = until_implementation("").stage(
        "review",
        &format!("[[write:out.txt:tampered\n]]{}", json_block(APPROVED)),
    );
    let task = start(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let message = failure_of(&mut h, &task.id).await;
    assert!(message.contains("out.txt"), "{message}");
    let task = h.thread(&task.id).await;
    assert_eq!(task.stage, Some(Stage::Review));
    assert!(task.pr.is_none() && !h.bins.gh_calls().contains("pr create"));
    // Nothing is reverted: what the reviewer wrote is still there.
    let text = std::fs::read_to_string(task.worktree.unwrap().join("out.txt")).unwrap();
    assert_eq!(text, "tampered\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_moves_head_fails() {
    let mut h = Harness::new().await;
    let (project, repo, _origin) = setup(&mut h).await;
    let stray = stray_commit(repo.path());
    // The fake agent cannot run git: it moves the task's branch (and so HEAD) by writing
    // the loose ref, the branch name being the slug of the title.
    let branch = repo.path().join(".git/refs/heads/apex/add-out-file");
    let script = until_implementation("").stage(
        "review",
        &format!(
            "[[write:{}:{stray}\n]]{}",
            branch.display(),
            json_block(APPROVED)
        ),
    );
    let task = start(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let message = failure_of(&mut h, &task.id).await;
    assert!(
        message.contains("HEAD") && message.contains(&stray[..7]),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_only_leaves_untracked_files_passes() {
    let mut h = Harness::new().await;
    let (project, _repo, _origin) = setup(&mut h).await;
    let script = until_implementation("").stage(
        "review",
        &format!(
            "[[write:target/build.log:ran tests\n]]{}",
            json_block(APPROVED)
        ),
    );
    let task = start(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.status, Status::NeedsYou);
    assert!(task.worktree.unwrap().join("target/build.log").exists());
}
