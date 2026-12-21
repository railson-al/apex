#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Crashes, secrets, accounts coming and going, startup, data ownership and the workspace.

mod engine_support;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use apex_core::accounts::{Keychain, Secret};
use apex_core::engine::{Engine, EngineConfig, EngineOptions};
use apex_core::model::*;
use engine_support::*;
use tokio::sync::broadcast;

fn all_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_the_ui_was_sent_is_in_the_database_when_the_app_dies() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    h.engine
        .set_account_slots(account.id.clone(), 5)
        .await
        .unwrap();
    let (project, _repo, _origin) = h.project().await;
    let mut rx = h.engine.subscribe();
    let mut threads = Vec::new();
    for n in 0..5 {
        let prompt = format!("[[say:agent {n} starts]][[stream:300]][[hang]]");
        threads.push(h.new_thread(&project, &account, "sonnet", &prompt).await);
    }
    for t in &threads {
        h.until_items(&t.id, |i| has_agent_text(i, "starts").then_some(()))
            .await;
    }
    assert_eq!(h.engine.running_agents(), 5);
    // The app goes away in the middle of the work.
    h.engine.shutdown().await;
    let mut shown: HashMap<ItemId, String> = HashMap::new();
    let mut delta_events = 0;
    loop {
        match rx.try_recv() {
            Ok(Event::Item { item }) => {
                if let ItemBody::Agent { text } = item.body {
                    let entry = shown.entry(item.id).or_default();
                    if text.len() >= entry.len() {
                        *entry = text;
                    }
                }
            }
            Ok(Event::TextDelta { item_id, text, .. }) => {
                delta_events += 1;
                shown.entry(item_id).or_default().push_str(&text);
            }
            Ok(_) => {}
            Err(broadcast::error::TryRecvError::Lagged(n)) => panic!("lagged {n}"),
            Err(_) => break,
        }
    }
    assert!(delta_events > 0);
    h.reopen(|_| {}).await;
    let mut saved: HashMap<ItemId, String> = HashMap::new();
    for t in &threads {
        let thread = h.thread(&t.id).await;
        assert_eq!(thread.status, Status::NeedsYou);
        assert_eq!(thread.note, Note::Interrupted);
        for item in h.items(&t.id).await {
            if let ItemBody::Agent { text } = item.body {
                saved.insert(item.id, text);
            }
        }
    }
    assert!(!shown.is_empty());
    for (id, text) in &shown {
        let db = saved
            .get(id)
            .unwrap_or_else(|| panic!("item {id} was shown but not saved"));
        assert!(
            db.starts_with(text.as_str()),
            "shown {text:?} but saved {db:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_is_never_written_anywhere_but_the_keychain() {
    const KEY: &str = "sk-ant-api03-NOT-A-REAL-KEY-0123456789abcdef";
    let mut h = Harness::new().await;
    let account = h
        .engine
        .connect_account(
            Provider::Claude,
            AccountKind::ApiKey,
            "Key".into(),
            Some(Secret::new(KEY)),
        )
        .await
        .unwrap();
    let id = account.id.clone();
    let account = h
        .until(|s| {
            s.accounts
                .iter()
                .find(|a| a.id == id && a.state == AccountState::Ready && !a.models.is_empty())
                .cloned()
        })
        .await;
    assert_eq!(h.keychain.get(&id).unwrap().unwrap().expose(), KEY);
    let (project, _repo, _origin) = h.project().await;
    // The agent is made to print the key it was given; the engine must not keep it.
    let t = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            "[[env]][[echo-env:ANTHROPIC_API_KEY]][[stderr:oops]]",
        )
        .await;
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    assert!(
        agent_texts(&items).iter().any(|t| t.contains("apiKeysSet")),
        "the agent did get a key"
    );
    let export = h.data.path().join("export.json");
    h.engine.export_data(export.clone()).await.unwrap();
    h.engine.shutdown().await;

    let mut files = Vec::new();
    all_files(h.data.path(), &mut files);
    assert!(files.len() > 2);
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            !bytes.windows(KEY.len()).any(|w| w == KEY.as_bytes()),
            "the key is in {}",
            file.display()
        );
    }
    let log = apex_core::store::RawLog::read(h.data.path(), &t.id)
        .await
        .unwrap();
    assert!(!log.contains(KEY));
    assert!(
        !format!(
            "{:?}",
            h.engine
                .snapshot()
                .await
                .unwrap_or_else(|_| panic!("closed"))
        )
        .contains(KEY)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnecting_an_account_stops_its_agents_and_moves_the_board_to_another() {
    let mut h = Harness::new().await;
    let a = h.account(Provider::Claude, "A").await;
    let b = h.account(Provider::Claude, "B").await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let t = h
        .new_thread(
            &project,
            &a,
            "sonnet",
            &format!("[[spawn-child:{}]][[hang]]", fifo.path.display()),
        )
        .await;
    h.until_items(&t.id, child_pid).await;
    h.engine.disconnect_account(a.id.clone()).await.unwrap();
    closed(reader).await;
    let snap = h.engine.snapshot().await.unwrap();
    assert!(snap.accounts.iter().all(|x| x.id != a.id));
    let board = snap.board.unwrap();
    assert!(
        board
            .stages
            .values()
            .all(|s| s.selection.account_id != a.id)
    );
    let thread = h.until_thread(&t.id, |t| t.status != Status::Running).await;
    assert_ne!(thread.status, Status::Running);
    assert_eq!(h.engine.running_agents(), 0);
    // The other account is untouched and works.
    let t2 = h.new_thread(&project, &b, "sonnet", "[[say:fine]]").await;
    h.until_items(&t2.id, |i| has_agent_text(i, "fine").then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_is_fast_and_does_not_need_any_program() {
    let data = tempfile::TempDir::new().unwrap();
    let home = tempfile::TempDir::new().unwrap();
    let started = Instant::now();
    let engine = Engine::open_with(
        EngineConfig {
            data_dir: data.path().to_owned(),
            keychain: std::sync::Arc::new(apex_core::accounts::MemoryKeychain::default()),
        },
        EngineOptions {
            home: Some(home.path().to_owned()),
            background_setup: true,
            ..EngineOptions::default()
        },
    )
    .await
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{:?}",
        started.elapsed()
    );
    let snap = engine.snapshot().await.unwrap();
    assert!(snap.threads.is_empty() && snap.projects.is_empty());
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_own_login_is_adopted_at_the_first_start_with_a_default_board() {
    let mut h = Harness::new().await;
    // The user's own, already logged in, folder.
    std::fs::create_dir_all(h.home.path().join(".claude")).unwrap();
    // The fake codex is always logged in at the user's own folder (its logged-out marker only
    // works through CODEX_HOME, which a test home ignores). With it, two accounts would be
    // adopted and the default board would use whichever reports its models first. So only
    // Claude exists for this start: codex points to a program that is not there.
    let mut settings = h.engine.snapshot().await.unwrap().settings;
    settings
        .program_paths
        .insert("codex".to_owned(), h.home.path().join("no-such-codex"));
    h.engine.update_settings(settings).await.unwrap();
    h.engine.shutdown().await;
    h.reopen(|o| o.background_setup = true).await;
    let adopted = h
        .until(|s| {
            s.accounts
                .iter()
                .find(|a| {
                    a.provider == Provider::Claude
                        && a.state == AccountState::Ready
                        && !a.models.is_empty()
                })
                .cloned()
        })
        .await;
    let board = h.until(|s| s.board.clone()).await;
    assert_eq!(board.stages.len(), 4);
    assert!(board.approve_plan);
    assert!(
        board
            .stages
            .values()
            .all(|s| s.selection.account_id == adopted.id)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn data_can_be_exported_and_deleted_and_a_removed_project_keeps_its_repository() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[say:remember this]]")
        .await;
    h.until_note(&t.id, Note::Answered).await;
    let usage = h.engine.data_usage().await.unwrap();
    assert!(usage.conversations > 0);
    let export = h.data.path().join("out.json");
    h.engine.export_data(export.clone()).await.unwrap();
    let text = std::fs::read_to_string(&export).unwrap();
    assert!(text.contains("remember this"));

    h.engine.remove_project(project.id.clone()).await.unwrap();
    let snap = h.engine.snapshot().await.unwrap();
    assert!(snap.projects.is_empty() && snap.threads.is_empty());
    assert!(repo.path().join("README.md").exists());

    let (project, _repo2, _origin2) = h.project().await;
    h.new_thread(&project, &account, "sonnet", "[[say:again]]")
        .await;
    h.engine.delete_all_data().await.unwrap();
    let snap = h.engine.snapshot().await.unwrap();
    assert!(snap.projects.is_empty() && snap.threads.is_empty() && snap.accounts.is_empty());
    assert!(h.keychain.get(&account.id).unwrap().is_none());
    assert!(
        apex_core::store::RawLog::read(h.data.path(), &t.id)
            .await
            .unwrap_or_default()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_thread_reports_file_changes() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[say:hi]]")
        .await;
    h.until_note(&t.id, Note::Answered).await;
    h.engine.open_thread(Some(t.id.clone())).await.unwrap();
    let mut rx = h.engine.subscribe();
    std::fs::write(repo.path().join("new.txt"), "x").unwrap();
    let wait = async {
        loop {
            if let Ok(Event::FilesChanged { thread_id }) = rx.recv().await
                && thread_id == t.id
            {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, wait).await.unwrap();
    h.engine.open_thread(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_runs_in_the_thread_folder_and_reports_its_output_and_end() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[say:hi]]")
        .await;
    h.until_note(&t.id, Note::Answered).await;
    let mut rx = h.engine.subscribe();
    let term = h.engine.terminal_open(t.id.clone(), 80, 24).await.unwrap();
    h.engine
        .terminal_write(
            term.clone(),
            "echo from-the-terminal-$((20+22)); exit\n".into(),
        )
        .await
        .unwrap();
    let wait = async {
        let mut out = String::new();
        loop {
            match rx.recv().await {
                Ok(Event::TerminalOutput { terminal_id, data }) if terminal_id == term => {
                    assert!(data.len() <= 16 * 1024);
                    out.push_str(&data);
                }
                Ok(Event::TerminalClosed { terminal_id }) if terminal_id == term => return out,
                Ok(_) => {}
                Err(e) => panic!("{e}"),
            }
        }
    };
    let out = tokio::time::timeout(WAIT, wait).await.unwrap();
    assert!(out.contains("from-the-terminal-42"), "{out:?}");
}

/// The shell gives `shutdown` six seconds. A run that ignores every request and two
/// terminals that ignore the hang-up must not make it late, nor leave a process behind.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_ends_a_stuck_run_and_stubborn_terminals_in_time() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let t = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            &format!("[[spawn-child:{}]][[deaf]]", fifo.path.display()),
        )
        .await;
    h.until_items(&t.id, child_pid).await;
    for _ in 0..2 {
        let term = h.engine.terminal_open(t.id.clone(), 80, 24).await.unwrap();
        h.engine
            .terminal_write(term, "trap '' HUP TERM; while :; do sleep 1; done\n".into())
            .await
            .unwrap();
    }
    let started = Instant::now();
    h.engine.shutdown().await;
    let took = started.elapsed();
    assert!(took < Duration::from_millis(2800), "shutdown took {took:?}");
    closed(reader).await;
}
