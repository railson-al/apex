#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Loose threads, accounts, slots and the event guarantees.

mod engine_support;

use apex_core::model::*;
use engine_support::*;
use tokio::sync::broadcast;

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_runs_and_waits_for_the_user() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let thread = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            "[[say:hello there]] and more words\nsecond line",
        )
        .await;
    assert_eq!(thread.title, "[[say:hello there]] and more words");
    let thread = h.until_note(&thread.id, Note::Answered).await;
    assert_eq!(thread.status, Status::NeedsYou);
    let items = h.items(&thread.id).await;
    assert!(matches!(&items[0].body, ItemBody::User { .. }));
    assert!(has_agent_text(&items, "hello there"));
    assert_eq!(h.account_of(&account.id).await.in_use, 0);
    assert_eq!(h.engine.running_agents(), 0);
    // A second message continues the same conversation.
    h.engine
        .send_message(thread.id.clone(), "[[say:second answer]]".into())
        .await
        .unwrap();
    h.until_items(&thread.id, |i| {
        has_agent_text(i, "second answer").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untrusted_project_starts_nothing() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let repo = common::repo();
    let project = h.engine.add_project(repo.path().to_owned()).await.unwrap();
    assert!(!project.trusted);
    let new = NewThread {
        project_id: project.id.clone(),
        selection: selection(&account, "sonnet"),
        permission: Permission::Ask,
        text: "hello".into(),
        workspace: Workspace::Current { branch: None },
    };
    let err = h.engine.create_thread(new).await.unwrap_err();
    assert!(matches!(err, apex_core::Error::NotTrusted), "{err}");
    assert!(h.engine.snapshot().await.unwrap().threads.is_empty());
    // An empty thread can be made; writing in it is refused.
    let empty = h.new_thread(&project, &account, "sonnet", "").await;
    assert_eq!(empty.note, Note::WriteFirstMessage);
    let err = h
        .engine
        .send_message(empty.id, "hi".into())
        .await
        .unwrap_err();
    assert!(matches!(err, apex_core::Error::NotTrusted), "{err}");
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "t".into(),
            description: String::new(),
            stage_models: Default::default(),
            queue: true,
        })
        .await;
    assert!(matches!(task, Err(apex_core::Error::NotTrusted)));
}

fn env_of(items: &[Item]) -> Option<serde_json::Value> {
    agent_texts(items)
        .iter()
        .rev()
        .find_map(|t| serde_json::from_str(t.trim()).ok())
}

fn text_count(items: &[Item], needle: &str) -> usize {
    agent_texts(items)
        .iter()
        .filter(|t| t.contains(needle))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_accounts_of_one_provider_run_together_with_their_own_folders() {
    let mut h = Harness::new().await;
    let a = h.account(Provider::Claude, "A").await;
    let b = h.account(Provider::Claude, "B").await;
    let (project, _repo, _origin) = h.project().await;
    let ta = h
        .new_thread(
            &project,
            &a,
            "sonnet",
            "[[echo-env:CLAUDE_CONFIG_DIR]][[hang]]",
        )
        .await;
    let tb = h
        .new_thread(
            &project,
            &b,
            "sonnet",
            "[[echo-env:CLAUDE_CONFIG_DIR]][[hang]]",
        )
        .await;
    let dir_of = |items: &[Item]| {
        agent_texts(items).iter().find_map(|t| {
            t.trim()
                .strip_prefix("CLAUDE_CONFIG_DIR=")
                .map(str::to_owned)
        })
    };
    let da = h.until_items(&ta.id, dir_of).await;
    let db = h.until_items(&tb.id, dir_of).await;
    assert_ne!(da, db);
    assert!(!da.is_empty() && !db.is_empty());
    assert_eq!(h.engine.running_agents(), 2);
    assert_eq!(h.account_of(&a.id).await.in_use, 1);
    assert_eq!(h.account_of(&b.id).await.in_use, 1);
    h.engine.stop_thread(ta.id.clone()).await.unwrap();
    h.engine.stop_thread(tb.id.clone()).await.unwrap();
    h.until_note(&ta.id, Note::StoppedByUser).await;
    h.until_note(&tb.id, Note::StoppedByUser).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slots_queue_in_order_and_loose_threads_go_before_board_tasks() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let first = h
        .new_thread(&project, &account, "sonnet", "[[say:one]][[hang]]")
        .await;
    h.until_items(&first.id, |i| has_agent_text(i, "one").then_some(()))
        .await;
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "task".into(),
            description: "[[say:from the task]][[hang]]".into(),
            stage_models: Default::default(),
            queue: true,
        })
        .await
        .unwrap();
    h.until_note(&task.id, Note::InQueue { position: 1 }).await;
    let loose = h
        .new_thread(&project, &account, "sonnet", "[[say:loose]]")
        .await;
    // The loose thread was asked for later but goes first.
    h.until_note(&loose.id, Note::InQueue { position: 1 }).await;
    h.until_note(&task.id, Note::InQueue { position: 2 }).await;
    h.engine.stop_thread(first.id.clone()).await.unwrap();
    h.until_items(&loose.id, |i| has_agent_text(i, "loose").then_some(()))
        .await;
    h.until_items(&task.id, |i| {
        has_agent_text(i, "from the task").then_some(())
    })
    .await;
    assert_eq!(h.account_of(&account.id).await.in_use, 1);
    h.engine.stop_thread(task.id.clone()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_an_agent_kills_its_grandchildren() {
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
            &format!("[[spawn-child:{}]][[hang]]", fifo.path.display()),
        )
        .await;
    h.until_items(&t.id, child_pid).await;
    h.engine.stop_thread(t.id.clone()).await.unwrap();
    closed(reader).await;
    let t = h.until_note(&t.id, Note::StoppedByUser).await;
    assert_eq!(t.status, Status::NeedsYou);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_request_waits_for_the_answer() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[ask:ls -la]]")
        .await;
    h.until_note(&t.id, Note::WaitingPermission).await;
    let request = h
        .until_items(&t.id, |items| {
            items.iter().find_map(|i| match &i.body {
                ItemBody::Permission { request } if request.decision.is_none() => {
                    Some(request.clone())
                }
                _ => None,
            })
        })
        .await;
    assert!(request.detail.contains("ls -la"));
    h.engine
        .answer_permission(t.id.clone(), request.id.clone(), PermissionDecision::Allow)
        .await
        .unwrap();
    h.until_items(&t.id, |i| has_agent_text(i, "ran: ls -la").then_some(()))
        .await;
    h.until_note(&t.id, Note::Answered).await;
    // Answering twice is refused.
    assert!(
        h.engine
            .answer_permission(t.id.clone(), request.id, PermissionDecision::Deny)
            .await
            .is_err()
    );

    let t2 = h
        .new_thread(&project, &account, "sonnet", "[[ask:rm x]]")
        .await;
    h.until_note(&t2.id, Note::WaitingPermission).await;
    let request = h
        .until_items(&t2.id, |items| {
            items.iter().find_map(|i| match &i.body {
                ItemBody::Permission { request } => Some(request.clone()),
                _ => None,
            })
        })
        .await;
    h.engine
        .answer_permission(t2.id.clone(), request.id, PermissionDecision::Deny)
        .await
        .unwrap();
    h.until_items(&t2.id, |i| has_agent_text(i, "denied: rm x").then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_can_be_answered_after_the_agent_was_closed() {
    let mut h =
        Harness::with(|o| o.permission_timeout = std::time::Duration::from_millis(150)).await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let t = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            &format!("[[spawn-child:{}]][[ask:make it so]]", fifo.path.display()),
        )
        .await;
    // The waiting agent is closed: its whole process tree is gone.
    closed(reader).await;
    let t = h.until_note(&t.id, Note::WaitingPermission).await;
    assert_eq!(t.status, Status::NeedsYou);
    let request = h
        .until_items(&t.id, |items| {
            items.iter().find_map(|i| match &i.body {
                ItemBody::Permission { request } => Some(request.clone()),
                _ => None,
            })
        })
        .await;
    assert_eq!(request.decision, None);
    h.engine
        .answer_permission(t.id.clone(), request.id.clone(), PermissionDecision::Allow)
        .await
        .unwrap();
    // The answer reaches a new session as a message, and the decision is saved.
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    let decided = items.iter().any(|i| {
        matches!(&i.body, ItemBody::Permission { request: r } if r.id == request.id && r.decision == Some(PermissionDecision::Allow))
    });
    assert!(decided, "{items:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_session_is_closed_and_the_next_message_resumes_it() {
    let mut h = Harness::with(|o| o.idle_timeout = std::time::Duration::from_millis(150)).await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let t = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            &format!("[[spawn-child:{}]][[say:first]]", fifo.path.display()),
        )
        .await;
    h.until_note(&t.id, Note::Answered).await;
    closed(reader).await;
    h.engine
        .send_message(t.id.clone(), "[[env]]".into())
        .await
        .unwrap();
    let env = h.until_items(&t.id, env_of).await;
    let args = env["args"].to_string();
    assert!(args.contains("--resume"), "{args}");
    assert_eq!(text_count(&h.items(&t.id).await, "first"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_model_resumes_but_another_account_starts_over_with_the_conversation() {
    let mut h = Harness::new().await;
    let a = h.account(Provider::Claude, "A").await;
    let b = h.account(Provider::Claude, "B").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h.new_thread(&project, &a, "sonnet", "[[say:alpha]]").await;
    h.until_note(&t.id, Note::Answered).await;

    // Same account, another model: the session continues.
    h.engine
        .set_thread_selection(t.id.clone(), selection(&a, "opus"))
        .await
        .unwrap();
    h.engine
        .send_message(t.id.clone(), "[[say:beta]]".into())
        .await
        .unwrap();
    h.until_items(&t.id, |i| has_agent_text(i, "beta").then_some(()))
        .await;
    assert_eq!(text_count(&h.items(&t.id).await, "alpha"), 1);

    // Another account cannot resume it: the new session is given the conversation.
    h.until_note(&t.id, Note::Answered).await;
    h.engine
        .set_thread_selection(t.id.clone(), selection(&b, "sonnet"))
        .await
        .unwrap();
    h.engine
        .send_message(t.id.clone(), "[[say:gamma]]".into())
        .await
        .unwrap();
    h.until_items(&t.id, |i| has_agent_text(i, "gamma").then_some(()))
        .await;
    // The old request is in the transcript, so the fake agent runs it again.
    assert_eq!(text_count(&h.items(&t.id).await, "alpha"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_can_limit_the_accounts() {
    let mut h = Harness::new().await;
    let a = h.account(Provider::Claude, "A").await;
    let b = h.account(Provider::Claude, "B").await;
    let (project, _repo, _origin) = h.project().await;
    h.engine
        .set_allowed_accounts(project.id.clone(), Some(vec![a.id.clone()]))
        .await
        .unwrap();
    let denied = h
        .engine
        .create_thread(NewThread {
            project_id: project.id.clone(),
            selection: selection(&b, "sonnet"),
            permission: Permission::Ask,
            text: "hi".into(),
            workspace: Workspace::Current { branch: None },
        })
        .await;
    assert!(denied.is_err());
    h.new_thread(&project, &a, "sonnet", "[[say:ok]]").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_running_thread_stops_the_agent_and_forgets_everything() {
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
            &format!("[[spawn-child:{}]][[hang]]", fifo.path.display()),
        )
        .await;
    h.until_items(&t.id, child_pid).await;
    h.engine.delete_thread(t.id.clone()).await.unwrap();
    closed(reader).await;
    assert!(h.engine.snapshot().await.unwrap().threads.is_empty());
    assert!(h.engine.thread_items(t.id.clone(), None, 10).await.is_err());
    h.until(|s| (s.accounts.iter().all(|a| a.in_use == 0)).then_some(()))
        .await;
    assert_eq!(h.engine.running_agents(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_turn_is_folded_into_it() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[wait-fold]][[say:folded]]")
        .await;
    h.until_thread(&t.id, |t| t.status == Status::Running).await;
    h.engine
        .send_message(t.id.clone(), "extra words".into())
        .await
        .unwrap();
    h.until_items(&t.id, |i| has_agent_text(i, "folded").then_some(()))
        .await;
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    assert!(
        items
            .iter()
            .any(|i| matches!(&i.body, ItemBody::User { text } if text == "extra words"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_events_from_the_agent_are_skipped() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h
        .new_thread(
            &project,
            &account,
            "sonnet",
            "[[unknown-event]][[say:still here]]",
        )
        .await;
    h.until_note(&t.id, Note::Answered).await;
    assert!(has_agent_text(&h.items(&t.id).await, "still here"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_crashing_fails_the_thread_with_a_message() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h
        .new_thread(&project, &account, "sonnet", "[[crash]]")
        .await;
    let t = h.until_thread(&t.id, |t| t.status == Status::Failed).await;
    assert!(matches!(t.note, Note::Failed { .. }), "{:?}", t.note);
    h.until(|s| (s.accounts.iter().all(|a| a.in_use == 0)).then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn text_reaches_the_ui_in_batches_of_at_most_one_per_100_ms() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let mut rx = h.engine.subscribe();
    let t = h
        .new_thread(&project, &account, "sonnet", "[[stream:400]]")
        .await;
    let mut stamps = Vec::new();
    let mut text = String::new();
    let end = async {
        loop {
            match rx.recv().await {
                Ok(Event::TextDelta {
                    thread_id,
                    text: piece,
                    ..
                }) if thread_id == t.id => {
                    stamps.push(std::time::Instant::now());
                    text.push_str(&piece);
                }
                // The first words travel in the item itself, the rest as deltas.
                Ok(Event::Item { item }) if item.thread_id == t.id => {
                    if let ItemBody::Agent { text: first } = item.body
                        && text.is_empty()
                    {
                        text.push_str(&first);
                    }
                }
                Ok(Event::Thread { thread })
                    if thread.id == t.id && thread.note == Note::Answered =>
                {
                    return;
                }
                Ok(_) => {}
                Err(e) => panic!("{e}"),
            }
        }
    };
    tokio::time::timeout(WAIT, end).await.unwrap();
    let items = h.items(&t.id).await;
    let full = agent_texts(&items).concat();
    assert_eq!(text, full, "every delta arrived, in order");
    for pair in stamps.windows(2) {
        let gap = pair[1].duration_since(pair[0]);
        assert!(
            gap >= std::time::Duration::from_millis(80),
            "two batches {gap:?} apart"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_that_falls_behind_is_told_and_can_read_the_snapshot() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let mut slow = h.engine.subscribe();
    for _ in 0..1100 {
        h.new_thread(&project, &account, "sonnet", "").await;
    }
    assert!(matches!(
        slow.recv().await,
        Err(broadcast::error::RecvError::Lagged(_))
    ));
    assert_eq!(h.engine.snapshot().await.unwrap().threads.len(), 1100);
    // The engine is fine: new work still runs.
    let t = h
        .new_thread(&project, &account, "sonnet", "[[say:alive]]")
        .await;
    h.until_items(&t.id, |i| has_agent_text(i, "alive").then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_permission_applies_to_the_next_message() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = h.new_thread(&project, &account, "sonnet", "[[env]]").await;
    h.until_note(&t.id, Note::Answered).await;
    let first = env_of(&h.items(&t.id).await).unwrap()["args"].to_string();
    assert!(!first.contains("acceptEdits"), "{first}");
    h.engine
        .set_thread_permission(t.id.clone(), Permission::AutoEdit)
        .await
        .unwrap();
    h.engine
        .send_message(t.id.clone(), "[[env]]".into())
        .await
        .unwrap();
    let second = h
        .until_items(&t.id, |i| {
            let envs: Vec<_> = agent_texts(i)
                .iter()
                .filter_map(|t| serde_json::from_str::<serde_json::Value>(t.trim()).ok())
                .collect();
            (envs.len() == 2).then(|| envs[1]["args"].to_string())
        })
        .await;
    assert!(second.contains("acceptEdits"), "{second}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_queued_task_takes_it_out_of_the_queue_and_moves_the_others_up() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let first = h
        .new_thread(&project, &account, "sonnet", "[[say:one]][[hang]]")
        .await;
    h.until_items(&first.id, |i| has_agent_text(i, "one").then_some(()))
        .await;
    let mut tasks = Vec::new();
    for (name, position) in [("A", 1), ("B", 2)] {
        let task = h
            .engine
            .create_task(NewTask {
                project_id: project.id.clone(),
                title: name.into(),
                description: format!("[[say:from {name}]][[hang]]"),
                stage_models: Default::default(),
                queue: true,
            })
            .await
            .unwrap();
        h.until_note(&task.id, Note::InQueue { position }).await;
        tasks.push(task);
    }
    let (a, b) = (&tasks[0], &tasks[1]);
    h.engine.stop_thread(a.id.clone()).await.unwrap();
    let stopped = h.until_note(&a.id, Note::StoppedByUser).await;
    assert_eq!(stopped.status, Status::NeedsYou);
    // The one behind moves up without anyone asking.
    h.until_note(&b.id, Note::InQueue { position: 1 }).await;
    // When the slot frees, B starts and the stopped task never does.
    h.engine.stop_thread(first.id.clone()).await.unwrap();
    h.until_items(&b.id, |i| has_agent_text(i, "from B").then_some(()))
        .await;
    assert!(!has_agent_text(&h.items(&a.id).await, "from A"));
    assert_eq!(h.thread(&a.id).await.note, Note::StoppedByUser);
    assert_eq!(h.account_of(&account.id).await.in_use, 1);
    h.engine.stop_thread(b.id.clone()).await.unwrap();
}
