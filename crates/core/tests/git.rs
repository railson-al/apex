// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use apex_core::Error;
use apex_core::git::{self as eg, CommitOutcome, RemoveOutcome};
use apex_core::model::{BaseRef, ChangeKind, CheckState, DiffLineKind, PrState, ThreadId};
use common::{add_remote, empty_repo, git, repo};
use tempfile::TempDir;
use tokio::sync::{Mutex, MutexGuard};

/// A script written and run while another test forks fails with ETXTBSY, so the
/// tests of this file take turns.
static TURN: Mutex<()> = Mutex::const_new(());

async fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().await
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn local_main() -> BaseRef {
    BaseRef::Local {
        name: "main".into(),
    }
}

fn tid() -> ThreadId {
    ThreadId("abcdef0123456789".into())
}

fn change<'a>(
    files: &'a [apex_core::model::ChangedFile],
    path: &str,
) -> &'a apex_core::model::ChangedFile {
    files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} not in {files:?}"))
}

#[tokio::test]
async fn repository_facts() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    assert!(eg::is_repo(dir).await);
    assert!(!eg::is_repo(TempDir::new().unwrap().path()).await);
    assert_eq!(
        eg::root(dir).await.unwrap().canonicalize().unwrap(),
        dir.canonicalize().unwrap()
    );
    assert_eq!(eg::current_branch(dir).await.unwrap(), "main");
    assert_eq!(eg::default_branch(dir).await.unwrap(), "main");
    assert!(!eg::has_remote(dir).await.unwrap());
    assert!(eg::head_commit(dir).await.unwrap().is_some());
    let _bare = add_remote(dir);
    assert!(eg::has_remote(dir).await.unwrap());
    git(dir, &["checkout", "-q", "--detach"]);
    let head = eg::current_branch(dir).await.unwrap();
    assert!((7..=12).contains(&head.len()) && head != "main", "{head}");
}

#[tokio::test]
async fn default_branch_prefers_origin_head_then_existing_names() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    git(dir, &["branch", "-m", "trunk"]);
    // No main, no master, nothing configured as such: the current branch.
    assert_eq!(eg::default_branch(dir).await.unwrap(), "trunk");
    git(dir, &["config", "init.defaultBranch", "trunk"]);
    git(dir, &["checkout", "-q", "-b", "other"]);
    assert_eq!(eg::default_branch(dir).await.unwrap(), "trunk");
    git(
        dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
    );
    assert_eq!(eg::default_branch(dir).await.unwrap(), "develop");
}

#[tokio::test]
async fn status_counts_odd_names_and_untracked() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    write(dir, "tracked.txt", "one\ntwo\nthree\n");
    write(dir, "old name.txt", "a\nb\nc\nd\ne\nf\ng\nh\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "more"]);
    write(dir, "tracked.txt", "one\nTWO\nthree\nfour\n");
    git(dir, &["mv", "old name.txt", "novo nome.txt"]);
    std::fs::remove_file(dir.join("README.md")).unwrap();
    write(dir, "ação/ü ber.txt", "x\ny\n");
    write(dir, "-dash.txt", "no newline at end");
    write(dir, "new\nline.txt", "1\n");
    std::fs::write(dir.join("blob.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    // A name that is not UTF-8 is skipped, not fatal.
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = std::ffi::OsStr::from_bytes(b"bad\xff.txt");
        std::fs::write(dir.join(bad), "x\n").unwrap();
    }

    let status = eg::status(dir).await.unwrap();
    assert_eq!(status.branch, "main");
    let t = change(&status.files, "tracked.txt");
    assert_eq!((t.change, t.added, t.removed), (ChangeKind::Modified, 2, 1));
    assert_eq!(
        change(&status.files, "README.md").change,
        ChangeKind::Deleted
    );
    assert_eq!(change(&status.files, "README.md").removed, 1);
    assert_eq!(
        change(&status.files, "novo nome.txt").change,
        ChangeKind::Renamed
    );
    let a = change(&status.files, "ação/ü ber.txt");
    assert_eq!((a.change, a.added, a.removed), (ChangeKind::Added, 2, 0));
    assert_eq!(change(&status.files, "-dash.txt").added, 1);
    assert_eq!(change(&status.files, "new\nline.txt").added, 1);
    assert_eq!(change(&status.files, "blob.bin").added, 0);
    assert!(status.files.iter().all(|f| !f.path.starts_with("bad")));
}

#[tokio::test]
async fn a_repository_without_commits_has_a_status_and_a_first_commit() {
    let _t = turn().await;
    let tmp = empty_repo();
    let dir = tmp.path();
    assert_eq!(eg::head_commit(dir).await.unwrap(), None);
    write(dir, "a b.txt", "1\n2\n");
    let status = eg::status(dir).await.unwrap();
    assert_eq!(status.branch, "main");
    assert_eq!(change(&status.files, "a b.txt").added, 2);
    assert!(!eg::diff(dir, "a b.txt").await.unwrap().lines.is_empty());
    assert_eq!(eg::default_branch(dir).await.unwrap(), "main");
    git(dir, &["add", "-A"]);
    write(dir, "a b.txt", "1\n2\n3\n");
    assert!(eg::status(dir).await.is_ok());
    assert!(matches!(
        eg::commit_all(dir, "first").await.unwrap(),
        CommitOutcome::Committed { .. }
    ));
    assert!(eg::head_commit(dir).await.unwrap().is_some());
}

#[tokio::test]
async fn diff_of_modified_untracked_renamed_binary_and_huge_files() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    write(dir, "-lines.txt", "a\nb\nc\n");
    write(dir, "from.txt", &"same line\n".repeat(20));
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "files"]);

    write(dir, "-lines.txt", "a\nB\nc\n");
    let d = eg::diff(dir, "-lines.txt").await.unwrap();
    let kinds: Vec<_> = d.lines.iter().map(|l| (l.kind, l.text.as_str())).collect();
    assert_eq!(
        kinds,
        [
            (DiffLineKind::Hunk, "@@ -1,3 +1,3 @@"),
            (DiffLineKind::Context, " a"),
            (DiffLineKind::Removed, "-b"),
            (DiffLineKind::Added, "+B"),
            (DiffLineKind::Context, " c"),
        ]
    );
    assert!(!d.truncated && !d.binary);

    write(dir, "sub dir/ñ.txt", "new\n");
    let d = eg::diff(dir, "sub dir/ñ.txt").await.unwrap();
    assert_eq!(d.lines.last().unwrap().text, "+new");

    git(dir, &["mv", "from.txt", "to.txt"]);
    write(
        dir,
        "to.txt",
        &format!("{}changed\n", "same line\n".repeat(20)),
    );
    let d = eg::diff(dir, "to.txt").await.unwrap();
    let added = d
        .lines
        .iter()
        .filter(|l| l.kind == DiffLineKind::Added)
        .count();
    assert_eq!(added, 1, "a rename shows only what changed: {d:?}");

    std::fs::write(dir.join("b.bin"), [0u8, 159, 146, 150]).unwrap();
    assert!(eg::diff(dir, "b.bin").await.unwrap().binary);

    write(dir, "huge.txt", &"0123456789\n".repeat(20_000));
    let d = eg::diff(dir, "huge.txt").await.unwrap();
    assert!(d.truncated);
    assert_eq!(d.lines.len(), 5000);

    // Glob characters are literal.
    write(dir, "star*.txt", "s\n");
    write(dir, "starX.txt", "x\n");
    let d = eg::diff(dir, "star*.txt").await.unwrap();
    assert_eq!(
        d.lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Added)
            .count(),
        1
    );
}

#[tokio::test]
async fn diff_never_runs_external_programs() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    let marker = dir.join("..").join(format!("ran-{}", std::process::id()));
    let script = tmp
        .path()
        .join("..")
        .join(format!("ext-{}.sh", std::process::id()));
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(dir, &["config", "diff.external", script.to_str().unwrap()]);
    write(dir, "t.txt", "a\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "t"]);
    write(dir, "t.txt", "b\n");
    let d = eg::diff(dir, "t.txt").await.unwrap();
    assert!(!d.lines.is_empty());
    assert!(!marker.exists());
    std::fs::remove_file(script).ok();
}

#[tokio::test]
async fn commit_all_commits_reports_nothing_and_surfaces_hook_output() {
    let _t = turn().await;
    let tmp = repo();
    let dir = tmp.path();
    assert_eq!(
        eg::commit_all(dir, "empty").await.unwrap(),
        CommitOutcome::NothingToCommit
    );
    write(dir, "é.txt", "x\n");
    let CommitOutcome::Committed { hash } = eg::commit_all(dir, "-weird: message\n\nbody")
        .await
        .unwrap()
    else {
        panic!("expected a commit");
    };
    assert!(!hash.is_empty());
    assert!(git(dir, &["log", "-1", "--format=%B"]).starts_with("-weird: message"));
    assert!(git(dir, &["status", "--porcelain"]).is_empty());

    // Hooks run, and what they print reaches the user.
    let hooks = dir.join(".hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'lint failed: fix it' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(dir, &["config", "core.hooksPath", ".hooks"]);
    write(dir, "more.txt", "y\n");
    match eg::commit_all(dir, "blocked").await {
        Err(Error::Git { message }) => assert!(message.contains("lint failed"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(eg::commit_all(dir, "  ").await.is_err());
}

#[tokio::test]
async fn worktrees_are_created_from_the_default_branch_with_unique_names() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    // The project sits on another branch: the worktree still starts at main.
    git(dir, &["checkout", "-q", "-b", "feature"]);
    write(dir, "feature-only.txt", "x\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "feature"]);

    let one = eg::create(dir, data.path(), "Correção do botão", &tid(), &local_main())
        .await
        .unwrap();
    assert_eq!(one.branch, "apex/correcao-do-botao");
    assert!(one.path.starts_with(data.path().join("worktrees")));
    assert!(one.path.ends_with("correcao-do-botao"));
    assert!(one.path.join("README.md").exists());
    assert!(!one.path.join("feature-only.txt").exists());
    let two = eg::create(dir, data.path(), "Correção do botão", &tid(), &local_main())
        .await
        .unwrap();
    assert_eq!(two.branch, "apex/correcao-do-botao-2");
    assert_ne!(one.path, two.path);
    let none = eg::create(dir, data.path(), "日本語", &tid(), &local_main())
        .await
        .unwrap();
    assert_eq!(none.branch, "apex/task-abcdef01");
    let long = eg::create(
        dir,
        data.path(),
        &"palavra ".repeat(30),
        &tid(),
        &local_main(),
    )
    .await
    .unwrap();
    assert!(long.branch.len() <= "apex/".len() + 40);
    assert!(git(dir, &["worktree", "list"]).contains("correcao-do-botao-2"));
    // Status works inside the worktree, where `.git` is a file.
    assert!(eg::status(&one.path).await.unwrap().files.is_empty());
}

#[tokio::test]
async fn creating_a_worktree_in_a_repository_without_commits_fails_clearly() {
    let _t = turn().await;
    let tmp = empty_repo();
    let data = TempDir::new().unwrap();
    assert!(matches!(
        eg::create(tmp.path(), data.path(), "x", &tid(), &local_main()).await,
        Err(Error::Git { .. })
    ));
}

#[tokio::test]
async fn removing_a_worktree_keeps_changes_and_only_deletes_merged_branches() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let wt = eg::create(dir, data.path(), "tarefa", &tid(), &local_main())
        .await
        .unwrap();

    // Untracked file: kept.
    write(&wt.path, "scratch.txt", "x\n");
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Dirty
    );
    assert!(wt.path.exists());
    // Modified tracked file: kept.
    std::fs::remove_file(wt.path.join("scratch.txt")).unwrap();
    write(&wt.path, "README.md", "changed\n");
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, true, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Dirty
    );
    assert!(wt.path.exists());

    // Committed work that is not merged: the folder goes, the branch stays.
    eg::commit_all(&wt.path, "work").await.unwrap();
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: false
        }
    );
    assert!(!wt.path.exists());
    assert!(git(dir, &["branch", "--list", &wt.branch]).contains(&wt.branch));

    // The caller says the PR was merged (a squash): the branch goes too.
    let wt = eg::create(dir, data.path(), "tarefa", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "x.txt", "x\n");
    eg::commit_all(&wt.path, "work").await.unwrap();
    let head = git(&wt.path, &["rev-parse", "HEAD"]);
    assert_eq!(
        eg::remove(
            dir,
            data.path(),
            &wt.path,
            &wt.branch,
            true,
            Some(head.trim()),
            None
        )
        .await
        .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: true
        }
    );
    assert!(git(dir, &["branch", "--list", &wt.branch]).is_empty());

    // A branch that git sees as merged goes without the caller's word.
    let wt = eg::create(dir, data.path(), "outra", &tid(), &local_main())
        .await
        .unwrap();
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: true
        }
    );
}

#[tokio::test]
async fn an_ignored_file_keeps_the_worktree_but_ignored_folders_do_not() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    write(dir, ".gitignore", ".env\nnode_modules/\ntarget/\n*.log\n");
    git(dir, &["add", ".gitignore"]);
    git(dir, &["commit", "-q", "-m", "ignore"]);
    let wt = eg::create(dir, data.path(), "tarefa", &tid(), &local_main())
        .await
        .unwrap();

    // Build output is regenerable, however much of it there is.
    write(&wt.path, "node_modules/pkg/index.js", "x\n");
    write(&wt.path, "target/debug/app", "x\n");
    // A file someone put there is not: `.env`, or a log that was being read.
    write(&wt.path, ".env", "SECRET=1\n");
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Dirty
    );
    assert_eq!(
        std::fs::read_to_string(wt.path.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    std::fs::remove_file(wt.path.join(".env")).unwrap();
    write(&wt.path, "docs/run.log", "x\n");
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Dirty,
        "an ignored file inside a folder that is not ignored"
    );
    std::fs::remove_file(wt.path.join("docs/run.log")).unwrap();

    // Only ignored folders left: the worktree goes, folders and all.
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, false, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: true
        }
    );
    assert!(!wt.path.exists());
}

#[tokio::test]
async fn remove_refuses_paths_outside_the_worktrees_folder_and_foreign_branches() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let wt = eg::create(dir, data.path(), "tarefa", &tid(), &local_main())
        .await
        .unwrap();
    for bad in [
        dir.to_owned(),
        data.path().to_owned(),
        data.path().join("worktrees"),
        data.path().join("worktrees/../elsewhere"),
        wt.path.join("../../../.."),
    ] {
        assert!(
            matches!(
                eg::remove(dir, data.path(), &bad, &wt.branch, true, None, None).await,
                Err(Error::Invalid(_))
            ),
            "{}",
            bad.display()
        );
    }
    assert!(matches!(
        eg::remove(dir, data.path(), &wt.path, "main", true, None, None).await,
        Err(Error::Invalid(_))
    ));
    assert!(dir.join("README.md").exists() && wt.path.exists());
    // A link into the worktrees folder that points outside is outside.
    let link = data.path().join("worktrees/link");
    std::os::unix::fs::symlink(dir, &link).unwrap();
    assert!(
        eg::remove(dir, data.path(), &link, &wt.branch, true, None, None)
            .await
            .is_err()
    );
    assert!(dir.join("README.md").exists());
}

#[tokio::test]
async fn dir_size_adds_files_and_ignores_links() {
    let tmp = TempDir::new().unwrap();
    write(tmp.path(), "a", &"x".repeat(100));
    write(tmp.path(), "d/b", &"x".repeat(50));
    std::os::unix::fs::symlink("/usr", tmp.path().join("link")).unwrap();
    let size = eg::dir_size(tmp.path()).await.unwrap();
    assert!((150..150 + 64).contains(&size), "{size}");
}

#[tokio::test]
async fn push_sends_apex_branches_only_and_never_the_default_branch() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let bare = add_remote(dir);
    let wt = eg::create(dir, data.path(), "enviar", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "x.txt", "x\n");
    eg::commit_all(&wt.path, "work").await.unwrap();

    eg::push(&wt.path, &wt.branch).await.unwrap();
    assert!(git(bare.path(), &["branch", "--list"]).contains("apex/enviar"));

    for refused in [
        "main",
        "feature/x",
        "apex/",
        "apex/a b",
        "-f",
        "apex/../main",
    ] {
        assert!(
            matches!(
                eg::push(&wt.path, refused).await,
                Err(Error::PushRefused(_))
            ),
            "{refused}"
        );
    }
    assert!(!git(bare.path(), &["branch", "--list"]).contains("main"));

    // Never forced: a diverged remote branch makes the push fail.
    git(&wt.path, &["commit", "-q", "--amend", "-m", "rewritten"]);
    assert!(matches!(
        eg::push(&wt.path, &wt.branch).await,
        Err(Error::Git { .. })
    ));
}

#[tokio::test]
async fn pr_file_diff_works_offline_from_the_merge_base() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let wt = eg::create(dir, data.path(), "pr", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "feature.txt", "hello\n");
    eg::commit_all(&wt.path, "feature").await.unwrap();
    // main moves on after the branch started: its change is not part of the PR.
    write(dir, "later.txt", "later\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "later"]);

    let d = eg::pr_file_diff(&wt.path, "main", "feature.txt")
        .await
        .unwrap();
    assert_eq!(d.lines.last().unwrap().text, "+hello");
    assert!(
        eg::pr_file_diff(&wt.path, "main", "later.txt")
            .await
            .unwrap()
            .lines
            .is_empty()
    );
    assert!(
        eg::pr_file_diff(&wt.path, "nope", "feature.txt")
            .await
            .is_err()
    );
    assert!(
        eg::pr_file_diff(&wt.path, "-x", "feature.txt")
            .await
            .is_err()
    );
}

// -------------------------------------------------------------------------- gh

const VIEW: &str = r#"{"number":7,"url":"https://github.com/o/r/pull/7","title":"A title","baseRefName":"main","state":"OPEN","isDraft":true,"createdAt":"2024-03-01T00:00:00Z","statusCheckRollup":[{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2024-03-01T00:00:00Z","completedAt":"2024-03-01T00:02:00Z"},{"__typename":"StatusContext","context":"lint","state":"PENDING"}],"files":[{"path":"a.rs","additions":3,"deletions":1}]}"#;

/// A `gh` that logs its arguments and answers from files next to it.
fn fake_gh(dir: &Path, files: &[(&str, &str)]) -> std::path::PathBuf {
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let script = dir.join("gh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/calls.log"
if [ -f "$d/fail.txt" ]; then cat "$d/fail.txt" >&2; exit 1; fi
case "$1 $2" in
  "pr list") cat "$d/list.json" ;;
  "pr create") cat > "$d/body.txt"; echo "https://github.com/o/r/pull/7" ;;
  "pr view") cat "$d/view.json" ;;
  "repo view") cat "$d/repo.json" ;;
  "pr merge") : ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

async fn pr_worktree() -> (TempDir, TempDir, eg::Worktree) {
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let wt = eg::create(tmp.path(), data.path(), "pr", &tid(), &local_main())
        .await
        .unwrap();
    (tmp, data, wt)
}

#[tokio::test]
async fn create_pr_sends_the_body_on_stdin_and_reads_the_result() {
    let _t = turn().await;
    let (_tmp, _data, wt) = pr_worktree().await;
    let bin = TempDir::new().unwrap();
    let gh = fake_gh(bin.path(), &[("list.json", "[]"), ("view.json", VIEW)]);
    let body = "Body with `ticks`, $vars and \"quotes\"\nline two";
    let pr = eg::create_pr(Some(&gh), &wt.path, "Title; rm -rf /", body, "main", true)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(bin.path().join("body.txt")).unwrap(),
        body
    );
    let calls = std::fs::read_to_string(bin.path().join("calls.log")).unwrap();
    assert!(
        calls.contains(
            "pr create --title Title; rm -rf / --body-file - --base main --head apex/pr --draft"
        ),
        "{calls}"
    );
    assert!(!calls.contains("--admin"));
    assert_eq!(
        (pr.number, pr.state, pr.base.as_str()),
        (7, PrState::Draft, "main")
    );
    assert_eq!(pr.opened_at, 1_709_251_200_000);
    assert_eq!(pr.files.len(), 1);
    assert_eq!((pr.files[0].added, pr.files[0].removed), (3, 1));
    assert_eq!(pr.checks.len(), 2);
    assert_eq!(
        (pr.checks[0].state, pr.checks[0].seconds),
        (CheckState::Passed, Some(120))
    );
    assert_eq!(
        (pr.checks[1].name.as_str(), pr.checks[1].state),
        ("lint", CheckState::Pending)
    );
}

#[tokio::test]
async fn create_pr_reuses_an_open_pr_of_the_branch() {
    let _t = turn().await;
    let (_tmp, _data, wt) = pr_worktree().await;
    let bin = TempDir::new().unwrap();
    let gh = fake_gh(
        bin.path(),
        &[("list.json", r#"[{"number":7}]"#), ("view.json", VIEW)],
    );
    let pr = eg::create_pr(Some(&gh), &wt.path, "t", "b", "main", false)
        .await
        .unwrap();
    assert_eq!(pr.number, 7);
    let calls = std::fs::read_to_string(bin.path().join("calls.log")).unwrap();
    assert!(!calls.contains("pr create"), "{calls}");
}

#[tokio::test]
async fn merge_uses_the_viewers_default_method_among_the_allowed_ones() {
    let _t = turn().await;
    let (_tmp, _data, wt) = pr_worktree().await;
    let bin = TempDir::new().unwrap();
    let repo_json = r#"{"squashMergeAllowed":true,"mergeCommitAllowed":true,"rebaseMergeAllowed":true,"viewerDefaultMergeMethod":"REBASE"}"#;
    let gh = fake_gh(bin.path(), &[("repo.json", repo_json)]);
    eg::merge_pr(Some(&gh), &wt.path, 7).await.unwrap();
    let calls = std::fs::read_to_string(bin.path().join("calls.log")).unwrap();
    assert!(calls.lines().any(|l| l == "pr merge 7 --rebase"), "{calls}");
    assert!(!calls.contains("--admin") && !calls.contains("--delete-branch"));
    let none = r#"{"squashMergeAllowed":false,"mergeCommitAllowed":false,"rebaseMergeAllowed":false,"viewerDefaultMergeMethod":"MERGE"}"#;
    std::fs::write(bin.path().join("repo.json"), none).unwrap();
    assert!(matches!(
        eg::merge_pr(Some(&gh), &wt.path, 7).await,
        Err(Error::Gh { .. })
    ));
}

#[tokio::test]
async fn gh_problems_have_clear_messages() {
    let _t = turn().await;
    let (_tmp, _data, wt) = pr_worktree().await;
    let bin = TempDir::new().unwrap();
    let gh = fake_gh(bin.path(), &[]);

    let missing = bin.path().join("nope");
    match eg::view_pr(Some(&missing), &wt.path, 1).await {
        Err(Error::Gh { message }) => assert!(message.contains("not installed"), "{message}"),
        other => panic!("{other:?}"),
    }
    std::fs::write(
        bin.path().join("fail.txt"),
        "To get started with GitHub CLI, please run:  gh auth login\n",
    )
    .unwrap();
    match eg::view_pr(Some(&gh), &wt.path, 1).await {
        Err(Error::Gh { message }) => assert!(message.contains("not logged in"), "{message}"),
        other => panic!("{other:?}"),
    }
    std::fs::write(
        bin.path().join("fail.txt"),
        "none of the git remotes configured for this repository point to a known GitHub host.\n",
    )
    .unwrap();
    match eg::view_pr(Some(&gh), &wt.path, 1).await {
        Err(Error::Gh { message }) => assert!(message.contains("no GitHub remote"), "{message}"),
        other => panic!("{other:?}"),
    }
    std::fs::write(
        bin.path().join("fail.txt"),
        "failed https://user:ghp_secret123@github.com/o/r.git\n",
    )
    .unwrap();
    match eg::view_pr(Some(&gh), &wt.path, 1).await {
        Err(Error::Gh { message }) => assert!(!message.contains("ghp_secret123"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_merged_pr_never_deletes_commits_that_were_not_pushed() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let bare = add_remote(dir);
    let wt = eg::create(dir, data.path(), "perda", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "a.txt", "a\n");
    eg::commit_all(&wt.path, "pushed").await.unwrap();
    eg::push(&wt.path, &wt.branch).await.unwrap();
    // Work made after the PR was merged exists only here.
    write(&wt.path, "b.txt", "b\n");
    eg::commit_all(&wt.path, "after the merge").await.unwrap();
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, true, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: false
        }
    );
    assert!(git(dir, &["branch", "--list", &wt.branch]).contains(&wt.branch));
    drop(bare);
}

#[tokio::test]
async fn a_merged_pr_deletes_the_branch_only_when_its_tip_is_known_elsewhere() {
    let _t = turn().await;
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let dir = tmp.path();
    let _bare = add_remote(dir);
    let wt = eg::create(dir, data.path(), "seguro", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "a.txt", "a\n");
    eg::commit_all(&wt.path, "work").await.unwrap();
    let tip = git(&wt.path, &["rev-parse", "HEAD"]);
    // Never pushed and no PR head given: kept, even though the caller says merged.
    assert_eq!(
        eg::remove(dir, data.path(), &wt.path, &wt.branch, true, None, None)
            .await
            .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: false
        }
    );
    let wt = eg::create(dir, data.path(), "outro", &tid(), &local_main())
        .await
        .unwrap();
    write(&wt.path, "b.txt", "b\n");
    eg::commit_all(&wt.path, "other").await.unwrap();
    // A head that does not contain the tip keeps it.
    assert_eq!(
        eg::remove(
            dir,
            data.path(),
            &wt.path,
            &wt.branch,
            true,
            Some(tip.trim()),
            None
        )
        .await
        .unwrap(),
        RemoveOutcome::Removed {
            branch_deleted: false
        }
    );
}

// ------------------------------------------------------------------- guard

#[tokio::test]
async fn branch_refs_match_the_exact_name_and_an_absent_ref_is_a_change() {
    let repo = repo();
    let _origin = add_remote(repo.path());
    git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    let before = eg::branch_refs(repo.path(), "main").await.unwrap();
    assert!(before.moves_to(&before, true).is_empty());
    // Neighbours with a longer name are not the branch.
    git(repo.path(), &["checkout", "-q", "-b", "main-2"]);
    git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(repo.path(), &["push", "-q", "origin", "main-2"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    assert!(
        before
            .moves_to(&eg::branch_refs(repo.path(), "main").await.unwrap(), true)
            .is_empty()
    );
    // The local branch moves, the remote-tracking one is deleted.
    git(repo.path(), &["update-ref", "refs/heads/main", "main-2"]);
    git(
        repo.path(),
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let after = eg::branch_refs(repo.path(), "main").await.unwrap();
    let moves = before.moves_to(&after, true);
    let names: Vec<_> = moves.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["refs/heads/main", "refs/remotes/origin/main"]);
    assert!(moves[0].before.is_some() && moves[0].after.is_some());
    assert!(moves[1].before.is_some() && moves[1].after.is_none());
    assert!(moves[1].to_string().contains("to nothing"), "{}", moves[1]);
    // Not a repository: no snapshot, and that is an error, not an empty snapshot.
    let plain = TempDir::new().unwrap();
    assert!(eg::branch_refs(plain.path(), "main").await.is_err());
}

#[tokio::test]
async fn the_tree_state_sees_tracked_changes_only_and_a_file_changed_further() {
    let repo = repo();
    let dir = repo.path();
    write(dir, "a.txt", "one\n");
    write(dir, "b.txt", "one\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "files"]);
    // Already modified before the snapshot.
    write(dir, "a.txt", "two\n");
    let before = eg::tree_state(dir).await.unwrap();
    assert!(before.changes_to(&before).is_empty());
    // Untracked output is allowed.
    write(dir, "target/out.log", "built\n");
    assert!(
        before
            .changes_to(&eg::tree_state(dir).await.unwrap())
            .is_empty()
    );
    // A modified file that changes further, and a clean one that changes.
    write(dir, "a.txt", "three\n");
    write(dir, "b.txt", "two\n");
    let change = before.changes_to(&eg::tree_state(dir).await.unwrap());
    assert_eq!(change.files, ["a.txt", "b.txt"]);
    assert!(change.head.is_none());
    // Putting a file back counts: it differs from the snapshot too.
    write(dir, "a.txt", "one\n");
    write(dir, "b.txt", "one\n");
    let change = before.changes_to(&eg::tree_state(dir).await.unwrap());
    assert_eq!(change.files, ["a.txt"]);
    // HEAD moving is reported with the hashes.
    write(dir, "a.txt", "four\n");
    git(dir, &["commit", "-q", "-a", "-m", "more"]);
    let change = before.changes_to(&eg::tree_state(dir).await.unwrap());
    assert!(change.head.is_some());
    assert!(change.to_string().contains("HEAD went from"), "{change}");
}

#[tokio::test]
async fn a_long_list_of_changed_files_is_cut() {
    let repo = repo();
    let dir = repo.path();
    for i in 0..25 {
        write(dir, &format!("f{i:02}.txt"), "x\n");
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "many"]);
    let before = eg::tree_state(dir).await.unwrap();
    for i in 0..25 {
        write(dir, &format!("f{i:02}.txt"), "y\n");
    }
    let change = before.changes_to(&eg::tree_state(dir).await.unwrap());
    assert_eq!(change.files.len(), 25);
    let text = change.to_string();
    assert!(
        text.contains("f09.txt") && !text.contains("f10.txt") && text.contains("and 15 more"),
        "{text}"
    );
}
