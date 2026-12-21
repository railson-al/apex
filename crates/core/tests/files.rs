// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::path::Path;
use std::time::Duration;

use apex_core::Error;
use apex_core::files::{Watcher, list_dir};
use apex_core::git as eg;
use apex_core::model::ChangeKind;
use common::{git, repo};
use tempfile::TempDir;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(20);
/// How long "nothing happens" is observed. Longer than the debounce.
const QUIET: Duration = Duration::from_millis(900);

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn lists_one_level_dirs_first_and_marks_changes() {
    let tmp = repo();
    let dir = tmp.path();
    write(dir, "src/lib.rs", "x\n");
    write(dir, "src/deep/a.rs", "x\n");
    write(dir, "Zeta.txt", "x\n");
    write(dir, "alpha.txt", "x\n");
    write(dir, "Beta/inner.txt", "x\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "files"]);
    write(dir, "src/deep/a.rs", "changed\n");
    write(dir, "alpha.txt", "changed\n");
    let status = eg::status(dir).await.unwrap();

    let top = list_dir(dir, "", &status.files).await.unwrap();
    let names: Vec<_> = top.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Beta", "src", "alpha.txt", "README.md", "Zeta.txt"]);
    let by = |n: &str| top.iter().find(|e| e.name == n).unwrap();
    assert!(by("src").is_dir && by("src").change == Some(ChangeKind::Modified));
    assert_eq!(by("Beta").change, None);
    assert_eq!(by("alpha.txt").change, Some(ChangeKind::Modified));
    assert_eq!(by("Zeta.txt").change, None);

    let deep = list_dir(dir, "src/deep", &status.files).await.unwrap();
    assert_eq!(deep.len(), 1);
    assert_eq!(deep[0].path, "src/deep/a.rs");
    assert_eq!(deep[0].change, Some(ChangeKind::Modified));
    // `./` and doubled slashes are harmless.
    assert_eq!(list_dir(dir, "./src//deep/", &[]).await.unwrap().len(), 1);
}

#[tokio::test]
async fn hides_git_and_handles_odd_names() {
    let tmp = repo();
    let dir = tmp.path();
    write(dir, "ação com espaço/ü.txt", "x\n");
    write(dir, "-dash", "x\n");
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = std::ffi::OsStr::from_bytes(b"bad\xff");
        std::fs::write(dir.join(bad), "x").unwrap();
    }
    let top = list_dir(dir, "", &[]).await.unwrap();
    let names: Vec<_> = top.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["ação com espaço", "-dash", "README.md"]);
    let inner = list_dir(dir, "ação com espaço", &[]).await.unwrap();
    assert_eq!(inner[0].path, "ação com espaço/ü.txt");
}

#[tokio::test]
async fn never_leaves_the_root() {
    let outer = TempDir::new().unwrap();
    let root = outer.path().join("project");
    write(&root, "a.txt", "x");
    write(outer.path(), "secret/s.txt", "x");
    std::os::unix::fs::symlink(outer.path().join("secret"), root.join("link")).unwrap();
    for rel in ["..", "../secret", "/etc", "a/../..", "link", "link/"] {
        assert!(
            matches!(
                list_dir(&root, rel, &[]).await,
                Err(Error::Invalid(_) | Error::Io(_))
            ),
            "{rel}"
        );
    }
    // The link itself is listed, as a file, and not followed.
    let top = list_dir(&root, "", &[]).await.unwrap();
    let link = top.iter().find(|e| e.name == "link").unwrap();
    assert!(!link.is_dir);
}

#[tokio::test]
async fn a_huge_folder_is_capped() {
    let tmp = TempDir::new().unwrap();
    for i in 0..2100 {
        std::fs::write(tmp.path().join(format!("f{i:04}")), "").unwrap();
    }
    assert_eq!(list_dir(tmp.path(), "", &[]).await.unwrap().len(), 2000);
}

#[tokio::test]
async fn a_change_in_a_file_gives_a_signal_and_a_burst_gives_one() {
    let tmp = repo();
    let dir = tmp.path();
    let mut watcher = Watcher::start(dir).await.unwrap();
    for i in 0..20 {
        write(dir, &format!("f{i}.txt"), "x\n");
    }
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    assert!(
        timeout(QUIET, watcher.changed()).await.is_err(),
        "the burst was one signal"
    );
}

#[tokio::test]
async fn new_folders_are_watched_and_ignored_ones_are_not() {
    let tmp = repo();
    let dir = tmp.path();
    write(dir, ".gitignore", "node_modules/\n");
    write(dir, "node_modules/pkg/index.js", "x\n");
    let mut watcher = Watcher::start(dir).await.unwrap();

    write(dir, "node_modules/pkg/index.js", "changed\n");
    write(dir, "node_modules/new/file.js", "x\n");
    assert!(
        timeout(QUIET, watcher.changed()).await.is_err(),
        "ignored folder gave a signal"
    );

    std::fs::create_dir(dir.join("fresh")).unwrap();
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    write(dir, "fresh/inside.txt", "x\n");
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    write(dir, "fresh/deeper/more/x.txt", "x\n");
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
}

#[tokio::test]
async fn branch_and_commit_changes_give_a_signal_but_git_internals_do_not() {
    let tmp = repo();
    let dir = tmp.path();
    let mut watcher = Watcher::start(dir).await.unwrap();
    git(dir, &["checkout", "-q", "-b", "other"]);
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    // Objects are written by every command; they say nothing the tree shows.
    write(dir, "../hash-me", "x\n");
    git(dir, &["hash-object", "-w", "../hash-me"]);
    assert!(timeout(QUIET, watcher.changed()).await.is_err());
}

#[tokio::test]
async fn a_worktree_watches_its_own_git_folder() {
    let tmp = repo();
    let data = TempDir::new().unwrap();
    let wt = eg::create(
        tmp.path(),
        data.path(),
        "w",
        &apex_core::model::ThreadId("t".into()),
        &apex_core::model::BaseRef::Local {
            name: "main".into(),
        },
    )
    .await
    .unwrap();
    let mut watcher = Watcher::start(&wt.path).await.unwrap();
    // Staging changes only the index, which lives outside the worktree.
    write(&wt.path, "x.txt", "x\n");
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    git(&wt.path, &["add", "-A"]);
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
    git(&wt.path, &["commit", "-q", "-m", "c"]);
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
}

#[tokio::test]
async fn a_folder_that_is_not_a_repository_is_watched_too() {
    let tmp = TempDir::new().unwrap();
    write(tmp.path(), "sub/a.txt", "x\n");
    let mut watcher = Watcher::start(tmp.path()).await.unwrap();
    write(tmp.path(), "sub/a.txt", "y\n");
    assert!(timeout(LONG, watcher.changed()).await.unwrap());
}
