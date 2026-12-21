#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Where a new thread works: the project folder on a chosen branch, or a worktree that starts
//! from `origin/<default>` (or the local branch). Board tasks follow the same base.

mod engine_support;

use std::path::Path;

use apex_core::Error;
use apex_core::model::*;
use engine_support::*;

struct Setup {
    h: Harness,
    account: Account,
    project: Project,
    repo: tempfile::TempDir,
    origin: tempfile::TempDir,
}

async fn setup() -> Setup {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, repo, origin) = h.project().await;
    Setup {
        h,
        account,
        project,
        repo,
        origin,
    }
}

async fn set_base(h: &Harness, base: WorktreeBase) {
    h.engine
        .update_settings(Settings {
            worktree_base: base,
            ..settings_with(&h.bins)
        })
        .await
        .unwrap();
}

fn new_thread(s: &Setup, text: &str, workspace: Workspace) -> NewThread {
    NewThread {
        project_id: s.project.id.clone(),
        selection: selection(&s.account, "sonnet"),
        permission: Permission::Ask,
        text: text.into(),
        workspace,
    }
}

fn worktree_of(base: Option<BaseRef>) -> Workspace {
    Workspace::Worktree { base }
}

/// The folder the agent says it ran in.
fn cwd_of(items: &[Item]) -> Option<std::path::PathBuf> {
    agent_texts(items).iter().rev().find_map(|t| {
        let value: serde_json::Value = serde_json::from_str(t.trim()).ok()?;
        Some(value.get("cwd")?.as_str()?.into())
    })
}

async fn agent_cwd(h: &mut Harness, id: &ThreadId) -> std::path::PathBuf {
    h.until_items(id, cwd_of).await
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().unwrap() == b.canonicalize().unwrap()
}

fn branches(repo: &Path) -> String {
    common::git(repo, &["branch", "--format=%(refname:short)"])
}

fn no_leftovers(s: &Setup) {
    assert_eq!(
        common::git(s.repo.path(), &["worktree", "list"])
            .lines()
            .count(),
        1,
        "a worktree was left behind"
    );
    assert!(!branches(s.repo.path()).contains("apex/"));
    let worktrees = s.h.data.path().join("worktrees");
    let any = std::fs::read_dir(&worktrees)
        .map(|d| {
            d.flatten()
                .any(|p| std::fs::read_dir(p.path()).is_ok_and(|mut c| c.next().is_some()))
        })
        .unwrap_or(false);
    assert!(!any, "a worktree folder was left behind");
}

// ------------------------------------------------------------------ worktrees

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_in_a_worktree_starts_from_the_remote_branch_and_runs_there() {
    let mut s = setup().await;
    let ahead = common::push_elsewhere(s.origin.path(), "theirs.txt");
    let main_before = common::git(s.repo.path(), &["rev-parse", "main"]);

    let thread =
        s.h.engine
            .create_thread(new_thread(&s, "[[env]]", worktree_of(None)))
            .await
            .unwrap();
    let wt = thread.worktree.clone().unwrap();
    assert!(thread.branch.as_deref().unwrap().starts_with("apex/"));
    assert_eq!(
        thread.base,
        Some(BaseRef::Remote {
            name: "main".into()
        })
    );
    assert_eq!(common::git(&wt, &["rev-parse", "HEAD"]).trim(), ahead);
    assert!(wt.join("theirs.txt").exists());
    // The user's folder and local branch are as they were.
    assert_eq!(
        common::git(s.repo.path(), &["rev-parse", "main"]),
        main_before
    );
    assert!(
        common::git(s.repo.path(), &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
    assert!(!s.repo.path().join("theirs.txt").exists());

    // The agent ran in the worktree; the panels look at it too.
    assert!(same(&agent_cwd(&mut s.h, &thread.id).await, &wt));
    let names: Vec<_> =
        s.h.engine
            .list_dir(thread.id.clone(), String::new())
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
    assert!(names.contains(&"theirs.txt".to_owned()), "{names:?}");
    let status = s.h.engine.git_status(thread.id.clone()).await.unwrap();
    assert_eq!(status.branch, thread.branch.clone().unwrap());
    // And it writes there: a commit from the Git tab lands on its branch only.
    std::fs::write(wt.join("mine.txt"), "mine\n").unwrap();
    s.h.engine
        .commit(thread.id.clone(), "mine".into())
        .await
        .unwrap();
    assert!(!common::git(s.repo.path(), &["log", "--format=%s", "main"]).contains("mine"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_setting_and_the_choice_decide_the_base() {
    let s = setup().await;
    common::push_elsewhere(s.origin.path(), "theirs.txt");
    common::git(s.repo.path(), &["branch", "side"]);

    set_base(&s.h, WorktreeBase::LocalDefault).await;
    let local =
        s.h.engine
            .create_thread(new_thread(&s, "", worktree_of(None)))
            .await
            .unwrap();
    assert_eq!(
        local.base,
        Some(BaseRef::Local {
            name: "main".into()
        })
    );
    assert!(!local.worktree.as_ref().unwrap().join("theirs.txt").exists());

    // The choice wins over the setting, both ways.
    let remote =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "",
                worktree_of(Some(BaseRef::Remote {
                    name: "main".into(),
                })),
            ))
            .await
            .unwrap();
    assert!(
        remote
            .worktree
            .as_ref()
            .unwrap()
            .join("theirs.txt")
            .exists()
    );
    set_base(&s.h, WorktreeBase::RemoteDefault).await;
    let side =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "",
                worktree_of(Some(BaseRef::Local {
                    name: "side".into(),
                })),
            ))
            .await
            .unwrap();
    assert_eq!(
        side.base,
        Some(BaseRef::Local {
            name: "side".into()
        })
    );
    assert!(!side.worktree.as_ref().unwrap().join("theirs.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_without_a_remote_uses_the_local_default_branch() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let repo = common::repo();
    let project = h.project_at(repo.path()).await;
    let thread = h
        .engine
        .create_thread(NewThread {
            project_id: project.id.clone(),
            selection: selection(&account, "sonnet"),
            permission: Permission::Ask,
            text: String::new(),
            workspace: worktree_of(None),
        })
        .await
        .unwrap();
    assert_eq!(
        thread.base,
        Some(BaseRef::Local {
            name: "main".into()
        })
    );
    assert!(thread.worktree.unwrap().join("README.md").exists());
    // Asking for the remote one explicitly is an error: there is none.
    let err = h
        .engine
        .create_thread(NewThread {
            project_id: project.id.clone(),
            selection: selection(&account, "sonnet"),
            permission: Permission::Ask,
            text: String::new(),
            workspace: worktree_of(Some(BaseRef::Remote {
                name: "main".into(),
            })),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_fetch_creates_nothing_and_never_starts_from_an_old_ref() {
    let s = setup().await;
    common::git(
        s.repo.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "http://me:topsecret99@127.0.0.1:1/x.git",
        ],
    );
    let err =
        s.h.engine
            .create_thread(new_thread(&s, "do it", worktree_of(None)))
            .await
            .unwrap_err();
    assert!(matches!(err, Error::FetchFailed { .. }), "{err}");
    assert!(!err.to_string().contains("topsecret99"), "{err}");
    assert!(s.h.engine.snapshot().await.unwrap().threads.is_empty());
    no_leftovers(&s);
    // The local base still works.
    let local =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "",
                worktree_of(Some(BaseRef::Local {
                    name: "main".into(),
                })),
            ))
            .await
            .unwrap();
    assert!(local.worktree.unwrap().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_when_the_thread_cannot_be_saved_after_its_worktree_was_made() {
    let s = setup().await;
    // With the store closed, the thread cannot be written: the worktree is already there.
    s.h.engine.shutdown().await;
    let err =
        s.h.engine
            .create_thread(new_thread(&s, "hello", worktree_of(None)))
            .await;
    assert!(err.is_err());
    no_leftovers(&s);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_thread_removes_its_worktree_only_when_nothing_is_lost() {
    let s = setup().await;
    let make = |text: &'static str| {
        let engine = s.h.engine.clone();
        let new = new_thread(&s, text, worktree_of(None));
        async move { engine.create_thread(new).await.unwrap() }
    };
    // Clean, no commits: folder and branch go.
    let clean = make("").await;
    let wt = clean.worktree.clone().unwrap();
    s.h.engine.delete_thread(clean.id.clone()).await.unwrap();
    assert!(!wt.exists());
    assert!(!branches(s.repo.path()).contains("apex/"));

    // Commits that exist only on its branch: the folder goes and the branch keeps them.
    let committed = make("").await;
    let wt = committed.worktree.clone().unwrap();
    std::fs::write(wt.join("work.txt"), "w\n").unwrap();
    s.h.engine
        .commit(committed.id.clone(), "work".into())
        .await
        .unwrap();
    s.h.engine
        .delete_thread(committed.id.clone())
        .await
        .unwrap();
    assert!(!wt.exists());
    assert!(branches(s.repo.path()).contains(committed.branch.as_deref().unwrap()));

    // Uncommitted work, and a commit that only a detached HEAD holds: the folder stays.
    let dirty = make("").await;
    let wt = dirty.worktree.clone().unwrap();
    std::fs::write(wt.join("scratch.txt"), "s\n").unwrap();
    s.h.engine.delete_thread(dirty.id.clone()).await.unwrap();
    assert!(wt.join("scratch.txt").exists());
    let detached = make("").await;
    let wt = detached.worktree.clone().unwrap();
    common::git(&wt, &["checkout", "-q", "--detach"]);
    std::fs::write(wt.join("only-here.txt"), "o\n").unwrap();
    common::git(&wt, &["add", "-A"]);
    common::git(&wt, &["commit", "-q", "-m", "only here"]);
    s.h.engine.delete_thread(detached.id.clone()).await.unwrap();
    assert!(wt.join("only-here.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_thread_keeps_its_folder_across_a_restart_and_says_when_it_is_gone() {
    let mut s = setup().await;
    let thread =
        s.h.engine
            .create_thread(new_thread(&s, "[[env]]", worktree_of(None)))
            .await
            .unwrap();
    let wt = thread.worktree.clone().unwrap();
    agent_cwd(&mut s.h, &thread.id).await;
    s.h.engine.shutdown().await;
    s.h.reopen(|_| {}).await;
    let back = s.h.thread(&thread.id).await;
    assert_eq!(back.worktree.as_deref(), Some(wt.as_path()));
    assert_eq!(back.base, thread.base);
    assert!(wt.exists());
    s.h.engine
        .send_message(thread.id.clone(), "[[env]]".into())
        .await
        .unwrap();
    s.h.until_items(&thread.id, |items| {
        (agent_texts(items)
            .iter()
            .filter(|t| t.contains("\"cwd\""))
            .count()
            == 2)
            .then_some(())
    })
    .await;
    let items = s.h.items(&thread.id).await;
    assert!(same(&cwd_of(&items).unwrap(), &wt));

    // Folder removed behind the app's back: an error, not the project folder.
    s.h.until_thread(&thread.id, |t| t.status == Status::NeedsYou)
        .await;
    std::fs::remove_dir_all(&wt).unwrap();
    let before = s.h.items(&thread.id).await.len();
    s.h.engine
        .send_message(thread.id.clone(), "[[env]]".into())
        .await
        .unwrap();
    let failed =
        s.h.until_thread(
            &thread.id,
            |t| matches!(&t.note, Note::Failed { message } if message.contains("gone")),
        )
        .await;
    assert_eq!(failed.status, Status::Failed);
    let items = s.h.items(&thread.id).await;
    assert!(
        agent_texts(&items[before..])
            .iter()
            .all(|t| !t.contains("\"cwd\"")),
        "an agent ran although the folder is gone"
    );
    assert!(matches!(
        s.h.engine.git_status(thread.id.clone()).await,
        Err(Error::WorktreeGone(_))
    ));
    assert!(matches!(
        s.h.engine.terminal_open(thread.id.clone(), 80, 24).await,
        Err(Error::WorktreeGone(_))
    ));
    // Opening it for the file watcher is not an error.
    s.h.engine
        .open_thread(Some(thread.id.clone()))
        .await
        .unwrap();
}

// -------------------------------------------------------------- project folder

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_in_the_project_folder_can_switch_branch_first() {
    let mut s = setup().await;
    common::git(s.repo.path(), &["branch", "feature"]);
    let thread =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "[[env]]",
                Workspace::Current {
                    branch: Some("feature".into()),
                },
            ))
            .await
            .unwrap();
    assert!(thread.worktree.is_none() && thread.branch.is_none() && thread.base.is_none());
    assert_eq!(
        common::git(s.repo.path(), &["branch", "--show-current"]).trim(),
        "feature"
    );
    assert!(same(&agent_cwd(&mut s.h, &thread.id).await, s.repo.path()));
    // The branch it already is on, or none: left as it is.
    s.h.until_thread(&thread.id, |t| t.status == Status::NeedsYou)
        .await;
    for branch in [None, Some("feature".to_owned())] {
        s.h.engine
            .create_thread(new_thread(&s, "", Workspace::Current { branch }))
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_branch_is_not_switched_under_a_thread_that_is_working_in_the_folder() {
    let mut s = setup().await;
    s.h.engine
        .set_account_slots(s.account.id.clone(), 2)
        .await
        .unwrap();
    common::git(s.repo.path(), &["branch", "feature"]);
    let busy =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "[[say:working]][[hang]]",
                Workspace::Current { branch: None },
            ))
            .await
            .unwrap();
    s.h.until_thread(&busy.id, |t| t.status == Status::Running)
        .await;
    let err =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "hi",
                Workspace::Current {
                    branch: Some("feature".into()),
                },
            ))
            .await
            .unwrap_err();
    assert!(matches!(err, Error::FolderBusy(_)), "{err}");
    assert_eq!(
        common::git(s.repo.path(), &["branch", "--show-current"]).trim(),
        "main"
    );
    assert_eq!(s.h.engine.snapshot().await.unwrap().threads.len(), 1);

    // A thread in its own worktree does not count, and neither does one that is done.
    let other =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "[[say:elsewhere]][[hang]]",
                worktree_of(None),
            ))
            .await
            .unwrap();
    s.h.until_thread(&other.id, |t| t.status == Status::Running)
        .await;
    s.h.engine.stop_thread(busy.id.clone()).await.unwrap();
    s.h.engine
        .create_thread(new_thread(
            &s,
            "",
            Workspace::Current {
                branch: Some("feature".into()),
            },
        ))
        .await
        .unwrap();
    assert_eq!(
        common::git(s.repo.path(), &["branch", "--show-current"]).trim(),
        "feature"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn git_refusing_the_switch_is_the_error_and_no_thread_is_made() {
    let s = setup().await;
    common::git(s.repo.path(), &["checkout", "-q", "-b", "feature"]);
    std::fs::write(s.repo.path().join("README.md"), "feature\n").unwrap();
    common::git(s.repo.path(), &["commit", "-qam", "feature"]);
    common::git(s.repo.path(), &["checkout", "-q", "main"]);
    std::fs::write(s.repo.path().join("README.md"), "my own edit\n").unwrap();
    let err =
        s.h.engine
            .create_thread(new_thread(
                &s,
                "go",
                Workspace::Current {
                    branch: Some("feature".into()),
                },
            ))
            .await
            .unwrap_err();
    assert!(
        matches!(&err, Error::Git { message } if message.contains("overwritten")),
        "{err}"
    );
    assert!(s.h.engine.snapshot().await.unwrap().threads.is_empty());
    assert_eq!(
        std::fs::read_to_string(s.repo.path().join("README.md")).unwrap(),
        "my own edit\n"
    );
    assert_eq!(
        common::git(s.repo.path(), &["branch", "--show-current"]).trim(),
        "main"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_only_branch_becomes_a_local_tracking_branch() {
    let s = setup().await;
    common::git(s.repo.path(), &["push", "-q", "origin", "main:release"]);
    common::git(s.repo.path(), &["fetch", "-q", "origin"]);
    let listed =
        s.h.engine
            .list_branches(s.project.id.clone())
            .await
            .unwrap();
    assert!(listed.remote.contains(&"release".to_owned()));
    assert!(!listed.local.iter().any(|b| b.name == "release"));
    s.h.engine
        .create_thread(new_thread(
            &s,
            "",
            Workspace::Current {
                branch: Some("release".into()),
            },
        ))
        .await
        .unwrap();
    assert_eq!(
        common::git(s.repo.path(), &["config", "branch.release.remote"]).trim(),
        "origin"
    );
    assert_eq!(
        s.h.engine
            .list_branches(s.project.id.clone())
            .await
            .unwrap()
            .current
            .as_deref(),
        Some("release")
    );
}

// ----------------------------------------------------------------- board tasks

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

async fn queue(s: &Setup, title: &str, script: Script) -> Thread {
    s.h.engine
        .create_task(NewTask {
            project_id: s.project.id.clone(),
            title: title.into(),
            description: script.build(),
            stage_models: Default::default(),
            queue: true,
        })
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_starts_from_the_remote_and_only_its_own_work_is_compared() {
    let mut s = setup().await;
    s.h.engine
        .update_board(None, Some(board(&s.account)))
        .await
        .unwrap();
    let ahead = common::push_elsewhere(s.origin.path(), "theirs.txt");
    let script = Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!("[[write:out.txt:hello\n]]{}", json_block(IMPL)),
        )
        .stage(
            "review",
            &format!("[[show-prompt]]{}", json_block(APPROVED)),
        );
    let task = queue(&s, "Add out file", script).await;
    let task = s.h.until_note(&task.id, Note::PlanReady).await;
    assert_eq!(
        task.base,
        Some(BaseRef::Remote {
            name: "main".into()
        })
    );
    let wt = task.worktree.clone().unwrap();
    assert!(
        wt.join("theirs.txt").exists(),
        "the worktree started from the old local branch"
    );
    assert_eq!(common::git(&wt, &["rev-parse", "HEAD"]).trim(), ahead);

    s.h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = s.h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    // The commits of the branch: the task's own, not the other person's.
    let log = common::git(&wt, &["log", "--format=%s", "origin/main..HEAD"]);
    assert_eq!(log.trim(), "feat: add out.txt");
    // The reviewer is told to look from where the task began: the remote's commit.
    let items = s.h.items(&task.id).await;
    let prompt = agent_texts(&items)
        .into_iter()
        .find(|t| t.starts_with("prompt: ") && t.contains("git diff"))
        .expect("the review prompt");
    assert!(
        prompt.contains(&format!("git diff {ahead}..HEAD")),
        "{prompt}"
    );
    // The files of the PR in the app are the task's.
    let mine =
        s.h.engine
            .pr_file_diff(task.id.clone(), "out.txt".into())
            .await
            .unwrap();
    assert!(!mine.lines.is_empty());
    let theirs =
        s.h.engine
            .pr_file_diff(task.id.clone(), "theirs.txt".into())
            .await
            .unwrap();
    assert!(theirs.lines.is_empty());
    // The PR is made against the default branch by name.
    assert!(
        s.h.bins.gh_calls().contains("--base main"),
        "{}",
        s.h.bins.gh_calls()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_made_before_the_base_was_recorded_is_compared_with_the_local_branch() {
    let mut s = setup().await;
    s.h.engine
        .update_board(None, Some(board(&s.account)))
        .await
        .unwrap();
    set_base(&s.h, WorktreeBase::LocalDefault).await;
    let task = queue(&s, "Add out file", happy_script()).await;
    let task = s.h.until_note(&task.id, Note::PlanReady).await;
    assert_eq!(
        task.base,
        Some(BaseRef::Local {
            name: "main".into()
        })
    );
    s.h.engine.approve_plan(task.id.clone()).await.unwrap();
    s.h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fetch_by_the_core_during_a_stage_is_not_the_agent_touching_the_default_branch() {
    let mut s = setup().await;
    s.h.engine
        .set_account_slots(s.account.id.clone(), 2)
        .await
        .unwrap();
    s.h.engine
        .update_board(None, Some(board(&s.account)))
        .await
        .unwrap();
    // Task A is in a stage when the remote moves and task B, starting, fetches it.
    let a = queue(
        &s,
        "Task A",
        Script::new().stage("searching", "[[say:a is working]][[hang]]"),
    )
    .await;
    s.h.until_thread(&a.id, |t| {
        t.status == Status::Running && t.worktree.is_some()
    })
    .await;
    s.h.until_items(&a.id, |items| {
        has_agent_text(items, "a is working").then_some(())
    })
    .await;
    let origin_before = common::git(s.repo.path(), &["rev-parse", "origin/main"]);
    common::push_elsewhere(s.origin.path(), "theirs.txt");
    let b = queue(
        &s,
        "Task B",
        Script::new().stage("searching", "[[say:b is working]][[hang]]"),
    )
    .await;
    s.h.until_items(&b.id, |items| {
        has_agent_text(items, "b is working").then_some(())
    })
    .await;
    assert_ne!(
        common::git(s.repo.path(), &["rev-parse", "origin/main"]),
        origin_before,
        "the second task did not fetch"
    );
    s.h.engine.stop_thread(a.id.clone()).await.unwrap();
    let a =
        s.h.until_thread(&a.id, |t| {
            t.status == Status::NeedsYou || t.status == Status::Failed
        })
        .await;
    assert_eq!(a.note, Note::StoppedByUser, "{:?}", a.note);
}
