// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Where a thread may work, at the git level: the branch lists, switching the project
//! folder, worktrees that start from a remote branch and the comparisons made with their base.

mod common;

use std::path::Path;

use apex_core::Error;
use apex_core::git::{self as eg, RemoveOutcome};
use apex_core::model::{BaseRef, ThreadId};
use common::{add_remote, empty_repo, git, git_env, push_elsewhere, repo};
use tempfile::TempDir;

fn tid() -> ThreadId {
    ThreadId("abcdef0123456789".into())
}

fn local(name: &str) -> BaseRef {
    BaseRef::Local { name: name.into() }
}

fn remote(name: &str) -> BaseRef {
    BaseRef::Remote { name: name.into() }
}

/// A project on `main` with a pushed `origin`.
fn with_origin() -> (TempDir, TempDir) {
    let tmp = repo();
    let origin = add_remote(tmp.path());
    git(tmp.path(), &["push", "-q", "-u", "origin", "main"]);
    (tmp, origin)
}

fn commit_on(dir: &Path, file: &str, date: &str) {
    std::fs::write(dir.join(file), "x\n").unwrap();
    git(dir, &["add", "-A"]);
    git_env(
        dir,
        &["commit", "-q", "-m", file],
        &[("GIT_COMMITTER_DATE", date), ("GIT_AUTHOR_DATE", date)],
    );
}

// ----------------------------------------------------------------- the lists

#[tokio::test]
async fn a_folder_that_is_not_a_repository_says_so() {
    let tmp = TempDir::new().unwrap();
    let b = eg::list_branches(tmp.path()).await.unwrap();
    assert!(!b.is_repo && !b.has_commits && b.local.is_empty() && b.remote.is_empty());
}

#[tokio::test]
async fn a_repository_without_commits_lists_nothing_and_has_no_default() {
    let tmp = empty_repo();
    let b = eg::list_branches(tmp.path()).await.unwrap();
    assert!(b.is_repo && !b.has_commits && !b.detached);
    assert_eq!(b.current.as_deref(), Some("main"));
    assert_eq!(b.default, None);
    assert!(b.local.is_empty() && b.remote.is_empty());
}

#[tokio::test]
async fn branches_come_most_recent_first_with_odd_names_and_a_detached_head() {
    let tmp = repo();
    let dir = tmp.path();
    git(dir, &["checkout", "-q", "-b", "old"]);
    commit_on(dir, "old.txt", "2028-01-01T00:00:00Z");
    git(dir, &["checkout", "-q", "-b", "feat/ünï-çode#1", "main"]);
    commit_on(dir, "new.txt", "2029-06-01T00:00:00Z");
    git(dir, &["checkout", "-q", "main"]);
    let b = eg::list_branches(dir).await.unwrap();
    let names: Vec<_> = b.local.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names[0], "feat/ünï-çode#1", "{names:?}");
    assert_eq!(names[1], "old", "{names:?}");
    assert!(names.contains(&"main"));
    assert_eq!(b.current.as_deref(), Some("main"));
    assert_eq!(b.default.as_deref(), Some("main"));
    assert!(!b.has_remote && !b.detached);

    git(dir, &["checkout", "-q", "--detach"]);
    let b = eg::list_branches(dir).await.unwrap();
    assert!(b.detached && b.current.is_none());
    assert_eq!(b.default.as_deref(), Some("main"));
}

#[tokio::test]
async fn a_branch_checked_out_in_another_worktree_is_marked_and_remote_branches_are_listed() {
    let (tmp, origin) = with_origin();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &local("main"))
        .await
        .unwrap();
    // A release branch that exists only on the remote.
    let other = TempDir::new().unwrap();
    git(
        other.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "w"],
    );
    git(
        &other.path().join("w"),
        &["push", "-q", "origin", "main:release"],
    );
    git(dir, &["fetch", "-q", "origin"]);

    let b = eg::list_branches(dir).await.unwrap();
    assert!(b.has_remote);
    let used = b.local.iter().find(|x| x.name == wt.branch).unwrap();
    assert_eq!(
        used.in_use.as_ref().unwrap().canonicalize().unwrap(),
        wt.path.canonicalize().unwrap()
    );
    let main = b.local.iter().find(|x| x.name == "main").unwrap();
    assert!(
        main.in_use.is_none(),
        "the project's own branch is not 'in use'"
    );
    assert!(b.remote.contains(&"release".to_owned()));
    assert!(b.remote.contains(&"main".to_owned()));
    assert!(!b.remote.contains(&"HEAD".to_owned()));
}

#[tokio::test]
async fn a_long_list_is_cut_with_a_flag_and_keeps_the_current_branch() {
    let tmp = repo();
    let dir = tmp.path();
    // The checked-out branch is the oldest of all.
    git_env(
        dir,
        &["commit", "-q", "--amend", "--no-edit"],
        &[
            ("GIT_COMMITTER_DATE", "2001-01-01T00:00:00Z"),
            ("GIT_AUTHOR_DATE", "2001-01-01T00:00:00Z"),
        ],
    );
    let head = git(dir, &["rev-parse", "HEAD"]);
    let refs: String = (0..230)
        .map(|n| format!("create refs/heads/b{n:03} {}\n", head.trim()))
        .collect();
    let mut child = std::process::Command::new("git")
        .args(["update-ref", "--stdin"])
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(refs.as_bytes())
            .unwrap();
    }
    assert!(child.wait().unwrap().success());
    let b = eg::list_branches(dir).await.unwrap();
    assert!(b.truncated);
    assert!(b.local.len() <= 201, "{}", b.local.len());
    assert!(b.local.iter().any(|x| x.name == "main"));
}

// ------------------------------------------------------------------ switching

#[tokio::test]
async fn switching_follows_git_and_never_forces() {
    let (tmp, origin) = with_origin();
    let dir = tmp.path();
    git(dir, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(dir.join("README.md"), "feature\n").unwrap();
    git(dir, &["commit", "-qam", "feature"]);
    git(dir, &["checkout", "-q", "main"]);

    // The same branch: nothing to do, even with changes in the way.
    std::fs::write(dir.join("README.md"), "mine\n").unwrap();
    eg::switch_branch(dir, "main").await.unwrap();
    // A change that the switch would lose: git refuses, and says why.
    match eg::switch_branch(dir, "feature").await {
        Err(Error::Git { message }) => assert!(message.contains("overwritten"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("README.md")).unwrap(),
        "mine\n"
    );
    assert_eq!(eg::current_branch(dir).await.unwrap(), "main");
    // Clean again: it switches. Names that cannot be a branch are refused before git runs.
    git(dir, &["checkout", "--", "README.md"]);
    eg::switch_branch(dir, "feature").await.unwrap();
    assert_eq!(eg::current_branch(dir).await.unwrap(), "feature");
    for bad in ["", "-c", "a..b", "x y"] {
        assert!(
            matches!(eg::switch_branch(dir, bad).await, Err(Error::Invalid(_))),
            "{bad:?}"
        );
    }
    // A branch that exists nowhere is git's error.
    assert!(matches!(
        eg::switch_branch(dir, "nope").await,
        Err(Error::Git { .. })
    ));

    // A branch only the remote has becomes a local one that tracks it.
    let other = TempDir::new().unwrap();
    git(
        other.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "w"],
    );
    git(
        &other.path().join("w"),
        &["push", "-q", "origin", "main:release"],
    );
    git(dir, &["fetch", "-q", "origin"]);
    eg::switch_branch(dir, "release").await.unwrap();
    assert_eq!(eg::current_branch(dir).await.unwrap(), "release");
    assert_eq!(
        git(dir, &["config", "branch.release.remote"]).trim(),
        "origin"
    );
}

#[tokio::test]
async fn a_branch_in_use_by_a_worktree_cannot_be_switched_to() {
    let tmp = repo();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &local("main"))
        .await
        .unwrap();
    assert!(matches!(
        eg::switch_branch(dir, &wt.branch).await,
        Err(Error::Git { .. })
    ));
    assert_eq!(eg::current_branch(dir).await.unwrap(), "main");
}

// ------------------------------------------------------------------ the base

#[tokio::test]
async fn a_worktree_starts_from_the_fetched_remote_branch_not_the_old_local_one() {
    let (tmp, origin) = with_origin();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let ahead = push_elsewhere(origin.path(), "theirs.txt");
    let before = git(dir, &["rev-parse", "main"]);

    eg::fetch_base(dir, "main").await.unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &remote("main"))
        .await
        .unwrap();
    assert_eq!(git(&wt.path, &["rev-parse", "HEAD"]).trim(), ahead);
    assert!(wt.path.join("theirs.txt").exists());
    // The local branch is not moved by it, and the project folder is not touched.
    assert_eq!(git(dir, &["rev-parse", "main"]), before);
    assert!(!dir.join("theirs.txt").exists());
}

#[tokio::test]
async fn a_failed_fetch_is_an_error_that_names_the_local_base_and_hides_credentials() {
    let (tmp, _origin) = with_origin();
    let dir = tmp.path();
    git(
        dir,
        &[
            "remote",
            "set-url",
            "origin",
            "http://someone:hunter2secret@127.0.0.1:1/x.git",
        ],
    );
    let err = eg::fetch_base(dir, "main").await.unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, Error::FetchFailed { .. }), "{text}");
    assert!(!text.contains("hunter2secret"), "{text}");
    assert!(text.contains("local branch"), "{text}");
    // A remote that does not have the branch fails the same way.
    git(dir, &["remote", "set-url", "origin", "/nonexistent/repo"]);
    assert!(matches!(
        eg::fetch_base(dir, "main").await,
        Err(Error::FetchFailed { .. })
    ));
}

#[tokio::test]
async fn a_base_that_is_missing_is_an_error_and_makes_nothing() {
    let tmp = repo();
    let data = TempDir::new().unwrap();
    for base in [local("nope"), remote("main"), local("-x")] {
        assert!(
            eg::create(tmp.path(), data.path(), "t", &tid(), &base)
                .await
                .is_err(),
            "{base:?}"
        );
    }
    assert_eq!(git(tmp.path(), &["worktree", "list"]).lines().count(), 1);
    assert!(git(tmp.path(), &["branch", "--list", "apex/*"]).is_empty());
}

#[tokio::test]
async fn discard_removes_only_the_worktree_and_branch_it_is_given() {
    let tmp = repo();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let keep = eg::create(dir, data.path(), "keep", &tid(), &local("main"))
        .await
        .unwrap();
    let made = eg::create(dir, data.path(), "made", &tid(), &local("main"))
        .await
        .unwrap();
    std::fs::write(made.path.join("x.txt"), "x").unwrap();
    eg::discard(dir, &made).await.unwrap();
    assert!(!made.path.exists());
    assert!(git(dir, &["branch", "--list", &made.branch]).is_empty());
    assert!(keep.path.exists());
    assert!(git(dir, &["branch", "--list", &keep.branch]).contains(&keep.branch));
    // Never a branch that is not an apex branch.
    let not_ours = eg::Worktree {
        path: data.path().join("nope"),
        branch: "main".into(),
    };
    assert!(eg::discard(dir, &not_ours).await.is_err());
}

// ------------------------------------------------------------ the comparisons

#[tokio::test]
async fn commits_are_counted_from_the_base_not_from_a_local_branch_that_is_behind() {
    let (tmp, origin) = with_origin();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let ahead = push_elsewhere(origin.path(), "theirs.txt");
    eg::fetch_base(dir, "main").await.unwrap();
    let base = remote("main");
    let wt = eg::create(dir, data.path(), "task", &tid(), &base)
        .await
        .unwrap();
    std::fs::write(wt.path.join("mine.txt"), "mine\n").unwrap();
    eg::commit_all(&wt.path, "mine").await.unwrap();

    let by_base = eg::compare_ref(dir, Some(&base)).await.unwrap();
    assert_eq!(by_base, "refs/remotes/origin/main");
    assert_eq!(eg::commits_ahead(&wt.path, &by_base).await.unwrap(), 1);
    assert_eq!(
        eg::merge_base(&wt.path, &by_base).await.unwrap().as_deref(),
        Some(ahead.as_str())
    );
    // Against the local branch, which is behind, the other person's commit would count.
    let by_local = eg::compare_ref(dir, None).await.unwrap();
    assert_eq!(by_local, "refs/heads/main");
    assert_eq!(eg::commits_ahead(&wt.path, &by_local).await.unwrap(), 2);
    // A base whose ref is gone falls back to the local branch.
    git(dir, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(
        eg::compare_ref(dir, Some(&base)).await.unwrap(),
        "refs/heads/main"
    );
}

#[tokio::test]
async fn the_pr_files_are_the_tasks_own_when_the_local_branch_is_behind() {
    let (tmp, origin) = with_origin();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    push_elsewhere(origin.path(), "theirs.txt");
    eg::fetch_base(dir, "main").await.unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &remote("main"))
        .await
        .unwrap();
    std::fs::write(wt.path.join("mine.txt"), "mine\n").unwrap();
    eg::commit_all(&wt.path, "mine").await.unwrap();

    let mine = eg::pr_file_diff(&wt.path, "main", "mine.txt")
        .await
        .unwrap();
    assert!(!mine.lines.is_empty());
    let theirs = eg::pr_file_diff(&wt.path, "main", "theirs.txt")
        .await
        .unwrap();
    assert!(
        theirs.lines.is_empty(),
        "another person's file is not the task's"
    );
}

// -------------------------------------------------------------------- removal

#[tokio::test]
async fn a_branch_merged_into_the_base_goes_even_when_the_local_branch_is_behind() {
    let (tmp, _origin) = with_origin();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let base = remote("main");
    eg::fetch_base(dir, "main").await.unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &base)
        .await
        .unwrap();
    std::fs::write(wt.path.join("mine.txt"), "mine\n").unwrap();
    eg::commit_all(&wt.path, "mine").await.unwrap();
    // Not merged anywhere yet: the branch stays.
    let out = eg::remove(
        dir,
        data.path(),
        &wt.path,
        &wt.branch,
        false,
        None,
        Some(&base),
    )
    .await
    .unwrap();
    assert_eq!(
        out,
        RemoveOutcome::Removed {
            branch_deleted: false
        }
    );

    // The same branch, merged on the remote and fetched: local main never moved.
    let wt = eg::create(dir, data.path(), "again", &tid(), &local(&wt.branch))
        .await
        .unwrap();
    git(
        dir,
        &["push", "-q", "origin", &format!("{}:main", wt.branch)],
    );
    git(dir, &["fetch", "-q", "origin"]);
    assert!(git(dir, &["rev-parse", "main"]) != git(dir, &["rev-parse", "origin/main"]));
    let out = eg::remove(
        dir,
        data.path(),
        &wt.path,
        &wt.branch,
        false,
        None,
        Some(&base),
    )
    .await
    .unwrap();
    assert_eq!(
        out,
        RemoveOutcome::Removed {
            branch_deleted: true
        }
    );
}

#[tokio::test]
async fn a_commit_that_only_a_detached_head_holds_keeps_the_folder() {
    let tmp = repo();
    let dir = tmp.path();
    let data = TempDir::new().unwrap();
    let wt = eg::create(dir, data.path(), "task", &tid(), &local("main"))
        .await
        .unwrap();
    git(&wt.path, &["checkout", "-q", "--detach"]);
    std::fs::write(wt.path.join("lost.txt"), "x\n").unwrap();
    git(&wt.path, &["add", "-A"]);
    git(&wt.path, &["commit", "-q", "-m", "only here"]);
    let out = eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
        .await
        .unwrap();
    assert_eq!(out, RemoveOutcome::Dirty);
    assert!(wt.path.join("lost.txt").exists());
    // Once a branch holds it, the folder may go.
    git(&wt.path, &["branch", "saved"]);
    let out = eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
        .await
        .unwrap();
    assert!(matches!(out, RemoveOutcome::Removed { .. }));
    assert!(!git(dir, &["branch", "--list", "saved"]).is_empty());
}
