#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

use super::*;

const LONG: Duration = Duration::from_secs(20);

/// A script written and executed while another thread forks fails with ETXTBSY,
/// so tests that spawn take turns.
static SPAWNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Runs `sh -c body` as a tree and returns it with the pid its first stdout line holds.
async fn tree(body: &str) -> (ProcessTree, i32, tokio::process::ChildStdout) {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", body])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut tree = ProcessTree::spawn(&mut cmd).unwrap();
    let stdout = tree.child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout);
    let mut line = String::new();
    timeout(LONG, lines.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    (tree, line.trim().parse().unwrap(), lines.into_inner())
}

/// The grandchild holds our stdout pipe, so EOF means every process of the tree is dead.
async fn assert_all_dead(mut stdout: tokio::process::ChildStdout) {
    let mut rest = Vec::new();
    timeout(LONG, stdout.read_to_end(&mut rest))
        .await
        .expect("tree still alive")
        .unwrap();
}

#[test]
fn data_dir_prefers_env_then_home() {
    let home = Some(PathBuf::from("/home/u"));
    assert_eq!(
        data_dir_from(Some("/tmp/x".into()), home.clone()).unwrap(),
        Path::new("/tmp/x")
    );
    assert_eq!(
        data_dir_from(Some("".into()), home.clone()).unwrap(),
        Path::new("/home/u/.apex")
    );
    assert_eq!(
        data_dir_from(None, home).unwrap(),
        Path::new("/home/u/.apex")
    );
    assert!(matches!(data_dir_from(None, None), Err(Error::NotFound(_))));
}

#[tokio::test]
async fn shell_path_ignores_profile_noise() {
    let _turn = SPAWNING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let shell = script(
        dir.path(),
        "fakeshell",
        r#"echo "welcome back"; printf '__APEX_PATH_START__/fake/bin:/other__APEX_PATH_END__'; echo bye"#,
    );
    let path = shell_path(&shell, LONG).await.unwrap();
    assert_eq!(path, OsString::from("/fake/bin:/other"));
}

#[tokio::test]
async fn shell_path_fails_cleanly() {
    let _turn = SPAWNING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let silent = script(dir.path(), "silent", "exit 1");
    assert!(shell_path(&silent, LONG).await.is_err());
    assert!(shell_path(&dir.path().join("missing"), LONG).await.is_err());
    let hung = script(dir.path(), "hung", "sleep 1000");
    let err = shell_path(&hung, Duration::from_millis(200))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("timed out"));
}

#[test]
fn merge_keeps_order_and_drops_duplicates() {
    let merged = merge(
        Some("/a:/b".into()),
        Some("/b:/c::".into()),
        vec!["/c".into(), "/d".into()],
    )
    .unwrap();
    assert_eq!(merged, OsString::from("/a:/b:/c:/d"));
}

#[tokio::test]
async fn find_program_searches_path_and_checks_override() {
    let dir = tempfile::tempdir().unwrap();
    let tool = script(dir.path(), "mytool", "true");
    std::fs::write(dir.path().join("plain"), "data").unwrap();

    let path = std::env::join_paths([dir.path()]).unwrap();
    assert_eq!(search("mytool", &path), Some(tool.clone()));
    assert_eq!(search("plain", &path), None, "not executable");
    assert_eq!(search("absent", &path), None);

    assert_eq!(find_program("mytool", Some(&tool)).await.unwrap(), tool);
    let err = find_program("mytool", Some(&dir.path().join("plain")))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::ProgramNotFound(n) if n == "mytool"));
}

#[test]
fn clean_env_removes_account_variables_only() {
    let names = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "OPENAI_API_KEY",
        "OPENAI_ORG_ID",
        "CODEX_API_KEY",
        "CODEX_HOME",
        "CLAUDECODE",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_CODE_ENTRYPOINT",
        "PATH",
        "HOME",
        "CLAUDE_OTHER",
        "CODEX_SOMETHING",
    ];
    let mut cmd = Command::new("true");
    remove_account_vars(&mut cmd, names.iter().map(OsString::from));
    let mut removed: Vec<_> = cmd
        .as_std()
        .get_envs()
        .filter(|(_, v)| v.is_none())
        .map(|(k, _)| k.to_str().unwrap().to_owned())
        .collect();
    removed.sort();
    let mut expected = names[..10].to_vec();
    expected.sort();
    assert_eq!(removed, expected);
}

#[tokio::test]
async fn kill_tree_kills_grandchildren_that_ignore_sigterm() {
    let _turn = SPAWNING.lock().await;
    // The shell and its sleep both ignore SIGTERM, so only the SIGKILL after the grace ends them.
    let (mut tree, _, stdout) = tree(r#"trap "" TERM; sleep 1000 & echo $!; wait"#).await;
    timeout(LONG, tree.kill_tree(Duration::from_millis(200)))
        .await
        .unwrap()
        .unwrap();
    assert_all_dead(stdout).await;
}

#[tokio::test]
async fn kill_tree_stops_polite_children_on_sigterm() {
    let _turn = SPAWNING.lock().await;
    let (mut tree, _, stdout) = tree("sleep 1000 & echo $!; wait").await;
    let status = timeout(LONG, tree.kill_tree(Duration::from_secs(10)))
        .await
        .unwrap()
        .unwrap();
    assert!(!status.success());
    assert_all_dead(stdout).await;
}

#[tokio::test]
async fn wait_kills_grandchildren_left_behind() {
    let _turn = SPAWNING.lock().await;
    let (mut tree, _, stdout) = tree("sleep 1000 & echo $!; exit 0").await;
    let status = timeout(LONG, tree.wait()).await.unwrap().unwrap();
    assert!(status.success());
    assert_all_dead(stdout).await;
}

#[tokio::test]
async fn dropping_the_tree_kills_the_group() {
    let _turn = SPAWNING.lock().await;
    let (tree, _, stdout) = tree("sleep 1000 & echo $!; wait").await;
    drop(tree);
    assert_all_dead(stdout).await;
}

#[tokio::test]
async fn child_path_is_cached_and_finds_the_system_shell() {
    let _turn = SPAWNING.lock().await;
    let first = child_path().await;
    assert!(std::ptr::eq(first, child_path().await));
    assert!(find_program("sh", None).await.unwrap().is_absolute());
}
