use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::Connection;

use super::*;
use crate::accounts::StoredAccount;
use crate::model::*;

fn selection() -> Selection {
    Selection {
        account_id: AccountId("a".into()),
        model: "sonnet".into(),
        effort: None,
    }
}

fn project(id: &str) -> Project {
    Project {
        id: ProjectId(id.into()),
        name: id.into(),
        path: PathBuf::from("/repo").join(id),
        trusted: true,
        allowed_accounts: None,
    }
}

fn thread(id: &str, project: &str, status: Status, updated_at: Millis) -> Thread {
    Thread {
        id: ThreadId(id.into()),
        project_id: ProjectId(project.into()),
        title: id.into(),
        description: String::new(),
        status,
        note: Note::None,
        selection: selection(),
        permission: Permission::Ask,
        stage: None,
        position: 0.0,
        branch: None,
        worktree: None,
        base: None,
        stage_models: Default::default(),
        review_rounds: 0,
        review: None,
        plan: None,
        research: None,
        pr: None,
        created_at: 1,
        updated_at,
    }
}

fn stored_account(id: &str, dir: &Path) -> StoredAccount {
    StoredAccount {
        account: Account {
            id: AccountId(id.into()),
            provider: Provider::Claude,
            kind: AccountKind::Subscription,
            name: id.into(),
            slots: 2,
            in_use: 3,
            state: AccountState::Ready,
            models: vec![ModelInfo {
                id: "sonnet".into(),
                name: "Sonnet".into(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
            }],
            email: None,
            plan: None,
            color: None,
        },
        config_dir: dir.to_owned(),
    }
}

async fn open(dir: &Path) -> Store {
    Store::open(dir).await.unwrap()
}

async fn seeded(dir: &Path) -> Store {
    let s = open(dir).await;
    s.upsert_project(&project("p")).await.unwrap();
    s.upsert_thread(&thread("t", "p", Status::Running, 10))
        .await
        .unwrap();
    s
}

fn raw(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("apex.db")).unwrap();
    c.busy_timeout(Duration::from_secs(5)).unwrap();
    c
}

fn agent(text: &str) -> ItemBody {
    ItemBody::Agent { text: text.into() }
}

#[tokio::test]
async fn migrates_from_zero_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path()).await.close().await.unwrap();
    let version = |d: &Path| -> i64 {
        raw(d)
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    };
    assert_eq!(version(dir.path()), 1);
    let s = seeded(dir.path()).await;
    s.close().await.unwrap();
    let s = open(dir.path()).await; // second open runs no migration and keeps data
    assert_eq!(s.load_snapshot().await.unwrap().projects.len(), 1);
    assert_eq!(version(dir.path()), 1);
}

#[tokio::test]
async fn newer_corrupt_and_foreign_databases_are_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("apex.db");

    open(dir.path()).await.close().await.unwrap();
    raw(dir.path())
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(Store::open(dir.path()).await, Err(Error::Invalid(m)) if m.contains("newer")));
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let garbage = b"this is not a database, but long enough to look like one ".repeat(100);
    std::fs::write(&path, &garbage).unwrap();
    assert!(matches!(
        Store::open(dir.path()).await,
        Err(Error::Invalid(_))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), garbage);

    std::fs::remove_file(&path).unwrap();
    raw(dir.path())
        .execute_batch("CREATE TABLE other (x)")
        .unwrap();
    assert!(matches!(
        Store::open(dir.path()).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn snapshot_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    s.upsert_account(&stored_account("acc", Path::new("/x")))
        .await
        .unwrap();
    let settings = Settings {
        notify: false,
        ..Settings::default()
    };
    s.save_settings(&settings).await.unwrap();
    let board = BoardConfig {
        stages: Default::default(),
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    };
    s.save_board(None, Some(&board)).await.unwrap();
    s.save_board(Some(&ProjectId("p".into())), Some(&board))
        .await
        .unwrap();

    let snap = s.load_snapshot().await.unwrap();
    assert_eq!(snap.projects, vec![project("p")]);
    assert_eq!(snap.threads.len(), 1);
    assert_eq!(snap.settings, settings);
    assert_eq!(snap.board, Some(board.clone()));
    assert_eq!(snap.project_boards.len(), 1);
    assert_eq!(snap.accounts[0].in_use, 0); // runtime state is not stored
    assert_eq!(snap.accounts[0].models.len(), 1);
    assert_eq!(
        s.account(&AccountId("acc".into()))
            .await
            .unwrap()
            .unwrap()
            .config_dir,
        Path::new("/x")
    );

    s.save_board(None, None).await.unwrap();
    assert_eq!(s.load_snapshot().await.unwrap().board, None);
    s.delete_project(&ProjectId("p".into())).await.unwrap();
    let snap = s.load_snapshot().await.unwrap();
    assert!(snap.threads.is_empty() && snap.project_boards.is_empty());
}

#[tokio::test]
async fn items_page_append_and_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    let t = ThreadId("t".into());
    let mut first = None;
    for i in 1..=5 {
        let item = s.insert_item(&t, agent(&format!("m{i}")), i).await.unwrap();
        assert_eq!(item.seq, i);
        first.get_or_insert(item);
    }
    let seqs = |items: Vec<Item>| items.iter().map(|i| i.seq).collect::<Vec<_>>();
    assert_eq!(seqs(s.page_items(&t, None, 2).await.unwrap()), [4, 5]);
    assert_eq!(seqs(s.page_items(&t, Some(4), 2).await.unwrap()), [2, 3]);
    assert_eq!(seqs(s.page_items(&t, Some(2), 10).await.unwrap()), [1]);

    let first = first.unwrap();
    s.append_text(&first.id, " \"more\"\n").await.unwrap();
    s.append_text(&first.id, "!").await.unwrap();
    let got = s.page_items(&t, Some(2), 1).await.unwrap().remove(0);
    assert_eq!(got.body, agent("m1 \"more\"\n!"));

    let user = s
        .insert_item(&t, ItemBody::User { text: "hi".into() }, 9)
        .await
        .unwrap();
    assert!(matches!(
        s.append_text(&user.id, "x").await,
        Err(Error::NotFound(_))
    ));

    let mut changed = got.clone();
    changed.body = agent("replaced");
    s.update_item(&changed).await.unwrap();
    assert_eq!(
        s.page_items(&t, Some(2), 1).await.unwrap()[0].body,
        agent("replaced")
    );

    s.delete_thread(&t).await.unwrap();
    assert!(s.page_items(&t, None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn thread_and_item_change_together_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    let mut t = thread("t", "p", Status::Running, 20);
    t.title = "new".into();
    let item = s
        .save_thread_with_item(
            &t,
            ItemChange::Insert {
                body: agent("a"),
                created_at: 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(s.load_snapshot().await.unwrap().threads[0].title, "new");

    t.title = "newer".into();
    let mut missing = item.clone();
    missing.id = ItemId("nope".into());
    assert!(
        s.save_thread_with_item(&t, ItemChange::Update(missing))
            .await
            .is_err()
    );
    assert_eq!(s.load_snapshot().await.unwrap().threads[0].title, "new");
    s.save_thread_with_item(&t, ItemChange::Update(item))
        .await
        .unwrap();
    assert_eq!(s.load_snapshot().await.unwrap().threads[0].title, "newer");
}

#[tokio::test]
async fn unknown_values_are_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    let t = ThreadId("t".into());
    s.insert_item(&t, agent("ok"), 1).await.unwrap();
    let c = raw(dir.path());
    c.execute(
        "INSERT INTO items (id, thread_id, seq, created_at, data) VALUES ('x', 't', 2, 2, '{\"type\":\"hologram\"}')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO threads (id, project_id, status, position, created_at, updated_at, data)
         VALUES ('future', 'p', 'sleeping', 0, 1, 1, '{\"status\":\"sleeping\"}')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO settings (id, data) VALUES (1, '{\"theme\":\"neon\"}')",
        [],
    )
    .unwrap();
    drop(c);
    assert_eq!(s.page_items(&t, None, 10).await.unwrap().len(), 1);
    let snap = s.load_snapshot().await.unwrap();
    assert_eq!(snap.threads.len(), 1);
    assert_eq!(snap.settings, Settings::default());
}

#[tokio::test]
async fn prune_only_old_done_threads() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(dir.path()).await;
    s.upsert_project(&project("p")).await.unwrap();
    let day = 86_400_000;
    let now = 100 * day;
    for (id, status, age) in [
        ("old-done", Status::Done, 40),
        ("new-done", Status::Done, 5),
        ("old-running", Status::Running, 40),
        ("old-queued", Status::Queued, 40),
        ("old-needs", Status::NeedsYou, 40),
        ("old-failed", Status::Failed, 40),
        ("old-done-alive", Status::Done, 40),
    ] {
        s.upsert_thread(&thread(id, "p", status, now - age * day))
            .await
            .unwrap();
    }
    s.set_running(&ThreadId("old-done-alive".into()), true)
        .await
        .unwrap();
    let gone = s.prune_done(30, now).await.unwrap();
    assert_eq!(gone, vec![ThreadId("old-done".into())]);
    assert_eq!(s.load_snapshot().await.unwrap().threads.len(), 6);
}

#[tokio::test]
async fn interrupted_threads_and_internal_state() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    let t = ThreadId("t".into());
    s.set_running(&t, true).await.unwrap();
    let mut internal = ThreadInternal::default();
    internal.stages.insert(
        AgentStage::Planning,
        StageRecord {
            session_id: Some("sess".into()),
            output: Some("plan".into()),
            account: None,
        },
    );
    internal.resumable = Some(AgentStage::Planning);
    s.set_thread_internal(&t, &internal).await.unwrap();
    s.upsert_thread(&thread("t", "p", Status::Running, 11))
        .await
        .unwrap(); // keeps internals
    assert_eq!(s.thread_internal(&t).await.unwrap(), internal);
    assert!(
        s.set_thread_internal(&ThreadId("no".into()), &internal)
            .await
            .is_err()
    );

    let changed = s.mark_interrupted(500).await.unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        (changed[0].status, &changed[0].note),
        (Status::NeedsYou, &Note::Interrupted)
    );
    let snap = s.load_snapshot().await.unwrap();
    assert_eq!(snap.threads[0].status, Status::NeedsYou);
    assert!(s.mark_interrupted(600).await.unwrap().is_empty());
}

#[tokio::test]
async fn committed_data_survives_a_kill() {
    let dir = tempfile::tempdir().unwrap();
    let s = seeded(dir.path()).await;
    s.insert_item(&ThreadId("t".into()), agent("shown"), 1)
        .await
        .unwrap();
    // The files as a killed process leaves them: no close, no checkpoint.
    let copy = tempfile::tempdir().unwrap();
    for f in std::fs::read_dir(dir.path()).unwrap().flatten() {
        std::fs::copy(f.path(), copy.path().join(f.file_name())).unwrap();
    }
    let reopened = open(copy.path()).await;
    let items = reopened
        .page_items(&ThreadId("t".into()), None, 10)
        .await
        .unwrap();
    assert_eq!(items[0].body, agent("shown"));
    // And a plain drop without close.
    drop(s);
    let s = open(dir.path()).await;
    assert_eq!(
        s.page_items(&ThreadId("t".into()), None, 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn raw_log_round_trip_redaction_and_cut_tail() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(dir.path()).await;
    let t = ThreadId("t".into());
    let mut log = s.raw_log(&t).await.unwrap().redact("sk-secret");
    log.append("hello sk-secret and sk-secret").await.unwrap();
    log.flush().await.unwrap();
    for i in 0..3000 {
        log.append(&format!("line {i} {}", "x".repeat(20)))
            .await
            .unwrap(); // several chunks
    }
    log.append("last").await.unwrap();
    drop(log); // flushes the tail
    let text = RawLog::read(dir.path(), &t).await.unwrap();
    assert!(text.starts_with("hello *** and ***\n"));
    assert!(text.ends_with("last\n") && text.contains("line 2999"));
    assert!(!text.contains("sk-secret"));

    // A kill in the middle of a write leaves a cut member: earlier lines still read.
    let path = rawlog::log_path(dir.path(), &t);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0]);
    std::fs::write(&path, bytes).unwrap();
    assert!(
        RawLog::read(dir.path(), &t)
            .await
            .unwrap()
            .ends_with("last\n")
    );

    s.delete_thread(&t).await.unwrap();
}

#[test]
fn old_logs_are_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (old, fresh) = (dir.path().join("old.log.gz"), dir.path().join("new.log.gz"));
    std::fs::write(&old, b"x").unwrap();
    std::fs::write(&fresh, b"x").unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(31 * 86_400);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    assert_eq!(
        rawlog::prune_logs(dir.path(), LOG_MAX_AGE, SystemTime::now()),
        1
    );
    assert!(!old.exists() && fresh.exists());
}

/// Accounts are JSON in `accounts.data`: a row written before e-mail, plan and color existed
/// must still load, with those fields empty.
#[tokio::test]
async fn an_account_row_from_before_identity_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path()).await.close().await.unwrap();
    let old = serde_json::json!({
        "id": "old", "provider": "claude", "kind": "subscription", "name": "Old",
        "slots": 1, "inUse": 0, "state": {"type": "ready"}, "models": []
    });
    raw(dir.path())
        .execute(
            "INSERT INTO accounts (id, config_dir, data) VALUES ('old', '/x', ?1)",
            [old.to_string()],
        )
        .unwrap();
    let s = open(dir.path()).await;
    let account = s
        .account(&AccountId("old".into()))
        .await
        .unwrap()
        .unwrap()
        .account;
    assert_eq!(account.name, "Old");
    assert_eq!(
        (account.email, account.plan, account.color),
        (None, None, None)
    );
}

#[tokio::test]
async fn usage_export_and_delete_all() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap(); // stands for ~/.claude and a repository
    let default_dir = outside.path().join(".claude");
    std::fs::create_dir(&default_dir).unwrap();
    std::fs::write(default_dir.join("login"), b"keep").unwrap();
    let managed = dir.path().join("accounts").join("m");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("login"), b"gone").unwrap();

    let s = seeded(dir.path()).await;
    s.upsert_account(&stored_account("d", &default_dir))
        .await
        .unwrap();
    let mut with_email = stored_account("m", &managed);
    with_email.account.email = Some("ana@example.com".into());
    with_email.account.plan = Some("pro".into());
    with_email.account.color = Some(AccountColor::Teal);
    s.upsert_account(&with_email).await.unwrap();
    s.insert_item(&ThreadId("t".into()), agent("hello export"), 1)
        .await
        .unwrap();
    let mut log = s.raw_log(&ThreadId("t".into())).await.unwrap();
    log.append("raw").await.unwrap();
    log.flush().await.unwrap();

    let worktree = outside.path().join("wt");
    std::fs::create_dir(&worktree).unwrap();
    std::fs::write(worktree.join("f"), vec![0u8; 1000]).unwrap();
    let usage = s.data_usage(vec![worktree]).await.unwrap();
    assert!(usage.conversations > 0 && usage.logs > 0 && usage.merged_worktrees == 1000);

    let out = dir.path().join("export.json");
    s.export_data(&out).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(json["projects"].as_array().unwrap().len(), 1);
    assert_eq!(json["threads"].as_array().unwrap().len(), 1);
    assert_eq!(json["items"][0]["body"]["text"], "hello export");
    assert_eq!(json["accounts"].as_array().unwrap().len(), 2);
    // The e-mail stays on this machine; the rest of the identity is in the file.
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(
        !text.contains("ana@example.com"),
        "the export carries an e-mail"
    );
    assert_eq!(json["accounts"][1]["email"], serde_json::Value::Null);
    assert_eq!(json["accounts"][1]["plan"], "pro");
    assert_eq!(json["accounts"][1]["color"], "teal");
    assert_eq!(
        s.account(&with_email.account.id)
            .await
            .unwrap()
            .unwrap()
            .account
            .email
            .as_deref(),
        Some("ana@example.com"),
        "exporting does not touch the stored account"
    );
    assert!(!dir.path().join(".export.json.tmp").exists());

    let ids = s.delete_all_data().await.unwrap();
    assert_eq!(ids.len(), 2);
    assert!(!managed.exists() && !dir.path().join("logs").exists());
    assert_eq!(std::fs::read(default_dir.join("login")).unwrap(), b"keep");
    assert!(s.load_snapshot().await.unwrap().projects.is_empty());
    s.upsert_project(&project("again")).await.unwrap(); // still usable
}
