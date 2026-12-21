//! The real `apex` binary against the fake agent: no network, no real provider.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use apex_core::accounts::MemoryKeychain;
use apex_core::engine::{Engine, EngineConfig, EngineOptions};
use apex_core::model::{ItemBody, Note, Status};
use tempfile::TempDir;

fn fake_agent() -> PathBuf {
    let status = Command::new(env!("CARGO"))
        .args(["build", "-q", "-p", "apex-fake-agent"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .unwrap();
    assert!(status.success(), "building the fake agent failed");
    let exe = std::env::current_exe().unwrap();
    exe.parent()
        .and_then(Path::parent)
        .unwrap()
        .join("fake-agent")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

struct Setup {
    data: TempDir,
    home: TempDir,
    bins: TempDir,
    repo: TempDir,
}

impl Setup {
    /// A data folder with a connected fake `claude` account and a trusted project.
    fn new() -> Self {
        let setup = Self {
            data: TempDir::new().unwrap(),
            home: TempDir::new().unwrap(),
            bins: TempDir::new().unwrap(),
            repo: TempDir::new().unwrap(),
        };
        std::os::unix::fs::symlink(fake_agent(), setup.bins.path().join("claude")).unwrap();
        let repo = setup.repo.path();
        git(repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "hello\n").unwrap();
        git(repo, &["add", "-A"]);
        git(
            repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        );
        let claude = setup.bins.path().join("claude");
        assert!(
            setup
                .run(&["program", "claude", claude.to_str().unwrap()])
                .status
                .success()
        );
        assert!(
            setup
                .run(&["accounts", "add", "claude", "main"])
                .status
                .success()
        );
        let add = setup.run(&["projects", "add", repo.to_str().unwrap(), "--trust"]);
        assert!(add.status.success());
        setup
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_apex"));
        cmd.args(args)
            .env("APEX_HOME", self.data.path())
            .env("HOME", self.home.path())
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .stdin(Stdio::null());
        cmd
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command(args).output().unwrap()
    }

    fn project(&self) -> String {
        self.repo
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_run_streams_the_answer_and_a_resume_continues_it() {
    let setup = Setup::new();
    let out = setup.run(&["run", &setup.project(), "hello [[say:first answer]]"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout(&out).contains("first answer"), "{}", stdout(&out));

    let list = stdout(&setup.run(&["threads"]));
    assert!(list.contains("NeedsYou"), "{list}");
    let id = list.split_whitespace().next().unwrap().to_owned();

    let out = setup.run(&["resume", &id, "again [[say:second answer]]"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout(&out).contains("second answer"), "{}", stdout(&out));
}

#[test]
fn an_unknown_command_prints_the_usage_and_fails() {
    let setup = Setup::new();
    let out = setup.run(&["nonsense"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("apex accounts"));
}

fn wait_for_line(child: &mut Child, needle: &str) -> String {
    let mut seen = String::new();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    for line in lines.by_ref() {
        let line = line.unwrap();
        seen.push_str(&line);
        seen.push('\n');
        if line.contains(needle) {
            break;
        }
    }
    assert!(seen.contains(needle), "never printed {needle}: {seen}");
    // Keep reading in the background so the child never blocks on a full pipe.
    std::thread::spawn(move || lines.for_each(drop));
    seen
}

fn engine_options(home: &Path) -> EngineOptions {
    EngineOptions {
        home: Some(home.to_owned()),
        background_setup: false,
        ..EngineOptions::default()
    }
}

#[tokio::test]
async fn ctrl_c_stops_the_agent_and_the_thread_waits_for_the_user() {
    let setup = Setup::new();
    let mut child = setup
        .command(&["run", &setup.project(), "go [[say:working]][[hang]]"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for_line(&mut child, "working");
    let signalled = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signalled.success());
    assert!(child.wait().unwrap().success());

    let engine = Engine::open_with(
        EngineConfig {
            data_dir: setup.data.path().to_owned(),
            keychain: Arc::new(MemoryKeychain::default()),
        },
        engine_options(setup.home.path()),
    )
    .await
    .unwrap();
    let thread = engine.snapshot().await.unwrap().threads.remove(0);
    assert_eq!(thread.status, Status::NeedsYou);
    assert_eq!(thread.note, Note::StoppedByUser);
    engine.shutdown().await;
}

/// Waits for the program to exit, bounded by a real timeout so a hang fails the test instead
/// of blocking it. A program that does not exit is killed.
fn wait_exit(mut child: Child) -> std::process::ExitStatus {
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(30)) {
        Ok(status) => status.unwrap(),
        Err(_) => {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            panic!("the program did not exit after the signal");
        }
    }
}

fn signal(child: &Child, name: &str) {
    let signalled = Command::new("kill")
        .args([name, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signalled.success());
}

async fn thread_after_exit(setup: &Setup) -> apex_core::model::Thread {
    let engine = Engine::open_with(
        EngineConfig {
            data_dir: setup.data.path().to_owned(),
            keychain: Arc::new(MemoryKeychain::default()),
        },
        engine_options(setup.home.path()),
    )
    .await
    .unwrap();
    let thread = engine.snapshot().await.unwrap().threads.remove(0);
    engine.shutdown().await;
    thread
}

/// SIGTERM is what a service manager or `kill` sends: it must stop the agent, its
/// grandchild included, like Ctrl+C does.
#[tokio::test]
async fn sigterm_stops_the_agent_and_its_grandchild() {
    let setup = Setup::new();
    let fifo = setup.data.path().join("child.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    // The grandchild has the FIFO as stdout: the reader sees EOF when it is dead.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::fs::File::open(fifo).unwrap(), &mut sink);
        let _ = tx.send(());
    });
    let prompt = format!(
        "go [[spawn-child:{}]][[say:working]][[hang]]",
        setup.data.path().join("child.fifo").display()
    );
    let mut child = setup
        .command(&["run", &setup.project(), &prompt])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for_line(&mut child, "working");
    signal(&child, "-TERM");
    assert!(wait_exit(child).success());
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .expect("the grandchild is still alive");

    let thread = thread_after_exit(&setup).await;
    assert_eq!(thread.status, Status::NeedsYou);
    assert_eq!(thread.note, Note::StoppedByUser);
}

/// While a permission question waits for an answer on stdin, a signal still stops the agent,
/// and the blocked read of an open stdin does not keep the program alive.
#[tokio::test]
async fn a_signal_during_a_permission_question_stops_the_agent() {
    for name in ["-INT", "-TERM"] {
        let setup = Setup::new();
        let mut child = setup
            .command(&["run", &setup.project(), "go [[ask:command]]"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Held open: stdin never reaches EOF.
        let _stdin = child.stdin.take();
        wait_for_line(&mut child, "[n] deny");
        signal(&child, name);
        assert!(wait_exit(child).success(), "{name}");

        let thread = thread_after_exit(&setup).await;
        assert_eq!(thread.status, Status::NeedsYou, "{name}");
        assert_eq!(thread.note, Note::StoppedByUser, "{name}");
    }
}

/// The program is killed with SIGKILL while the agent works: no chance to clean up. What it
/// printed was saved first, and the next start finds the thread interrupted.
#[tokio::test]
async fn killing_the_program_loses_nothing_it_showed() {
    let setup = Setup::new();
    let mut child = setup
        .command(&[
            "run",
            &setup.project(),
            "go [[say:shown before the kill]][[hang]]",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let printed = wait_for_line(&mut child, "shown before the kill");
    child.kill().unwrap();
    child.wait().unwrap();
    // The agent was started by the program that no longer exists.
    let _ = Command::new("pkill")
        .args(["-9", "-f", setup.bins.path().to_str().unwrap()])
        .status();

    let engine = Engine::open_with(
        EngineConfig {
            data_dir: setup.data.path().to_owned(),
            keychain: Arc::new(MemoryKeychain::default()),
        },
        engine_options(setup.home.path()),
    )
    .await
    .unwrap();
    let thread = engine.snapshot().await.unwrap().threads.remove(0);
    assert_eq!(thread.status, Status::NeedsYou);
    assert_eq!(thread.note, Note::Interrupted);
    let items = engine.thread_items(thread.id, None, 100).await.unwrap();
    let saved: String = items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::Agent { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        printed.contains(&saved) || saved.contains("shown before the kill"),
        "printed {printed:?}, saved {saved:?}"
    );
    assert!(saved.contains("shown before the kill"), "saved {saved:?}");
    engine.shutdown().await;
}
