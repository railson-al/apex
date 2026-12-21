#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Full access: the core answers the provider's permission requests, except for what pushes,
//! and a switch to it also answers what is waiting.

mod engine_support;

use std::time::Duration;

use apex_core::model::*;
use engine_support::*;
use tokio::sync::broadcast;

async fn thread_with(
    h: &mut Harness,
    project: &Project,
    account: &Account,
    permission: Permission,
    text: &str,
) -> Thread {
    h.engine
        .create_thread(NewThread {
            project_id: project.id.clone(),
            selection: selection(account, "sonnet"),
            permission,
            text: text.into(),
            workspace: Workspace::Current { branch: None },
        })
        .await
        .unwrap()
}

fn requests(items: &[Item]) -> Vec<PermissionRequest> {
    items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::Permission { request } => Some(request.clone()),
            _ => None,
        })
        .collect()
}

fn pending(items: &[Item]) -> Vec<PermissionRequest> {
    requests(items)
        .into_iter()
        .filter(|r| r.decision.is_none())
        .collect()
}

/// Waits until the thread shows that it waits for a permission and the request is saved: the
/// note changes first, so the note alone does not say the card exists yet.
async fn waits(h: &mut Harness, id: &ThreadId) -> Thread {
    let thread = h.until_note(id, Note::WaitingPermission).await;
    h.until_items(id, |i| (!pending(i).is_empty()).then_some(()))
        .await;
    thread
}

/// Whether any thread event so far showed the thread waiting for a permission.
fn saw_waiting(rx: &mut broadcast::Receiver<Event>) -> bool {
    let mut seen = false;
    loop {
        match rx.try_recv() {
            Ok(Event::Thread { thread }) => {
                seen |= thread.note == Note::WaitingPermission;
            }
            Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return seen,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn full_access_answers_a_request_without_asking_anyone() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = thread_with(
        &mut h,
        &project,
        &account,
        Permission::Full,
        "[[ask:ls -la]]",
    )
    .await;
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    assert!(has_agent_text(&items, "ran: ls -la"), "{items:#?}");
    // No card was made for it, and the thread never showed that it waited.
    assert!(requests(&items).is_empty(), "{items:#?}");
    assert!(!saw_waiting(&mut h.rx));
    assert_eq!(h.account_of(&account.id).await.in_use, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_full_access_the_request_still_waits() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    for permission in [Permission::Ask, Permission::AutoEdit] {
        let t = thread_with(&mut h, &project, &account, permission, "[[ask:ls]]").await;
        let t = waits(&mut h, &t.id).await;
        assert_eq!(t.status, Status::NeedsYou);
        let items = h.items(&t.id).await;
        let waiting = pending(&items);
        assert_eq!(waiting.len(), 1);
        // The account has one slot: answering frees it for the next thread.
        h.engine
            .answer_permission(
                t.id.clone(),
                waiting[0].id.clone(),
                PermissionDecision::Deny,
            )
            .await
            .unwrap();
        h.until_note(&t.id, Note::Answered).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_or_gh_still_goes_to_the_user_with_full_access() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    for command in [
        "git push origin main",
        "sh -c 'cd x && /usr/bin/git push'",
        "gh pr create --fill",
    ] {
        let t = thread_with(
            &mut h,
            &project,
            &account,
            Permission::Full,
            &format!("[[ask:{command}]]"),
        )
        .await;
        let t = waits(&mut h, &t.id).await;
        assert_eq!(t.status, Status::NeedsYou);
        let items = h.items(&t.id).await;
        let waiting = pending(&items);
        assert_eq!(waiting.len(), 1, "{command}");
        assert_eq!(waiting[0].detail, command);
        h.engine
            .answer_permission(
                t.id.clone(),
                waiting[0].id.clone(),
                PermissionDecision::Deny,
            )
            .await
            .unwrap();
        h.until_items(&t.id, |i| {
            has_agent_text(i, &format!("denied: {command}")).then_some(())
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_to_full_access_in_the_middle_of_a_turn_lets_it_go_on() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = thread_with(
        &mut h,
        &project,
        &account,
        Permission::Ask,
        "[[ask:ls]][[ask:pwd]]",
    )
    .await;
    waits(&mut h, &t.id).await;
    h.engine
        .set_thread_permission(t.id.clone(), Permission::Full)
        .await
        .unwrap();
    // The one that waited is answered, and the next one of the same turn is answered as it
    // arrives, with no card.
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    assert!(has_agent_text(&items, "ran: ls"), "{items:#?}");
    assert!(has_agent_text(&items, "ran: pwd"), "{items:#?}");
    let asked = requests(&items);
    assert_eq!(asked.len(), 1, "{items:#?}");
    assert_eq!(asked[0].decision, Some(PermissionDecision::Allow));
    assert_eq!(h.thread(&t.id).await.permission, Permission::Full);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_switch_answers_everything_that_waits_except_a_push() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = thread_with(
        &mut h,
        &project,
        &account,
        Permission::Ask,
        "[[ask-all:ls|git push origin x|pwd]]",
    )
    .await;
    h.until_items(&t.id, |i| (pending(i).len() == 3).then_some(()))
        .await;
    h.engine
        .set_thread_permission(t.id.clone(), Permission::Full)
        .await
        .unwrap();
    // Two are answered; the push is still there and the thread still waits for it.
    let waiting = h
        .until_items(&t.id, |i| {
            let left = pending(i);
            (left.len() == 1).then_some(left)
        })
        .await;
    assert_eq!(waiting[0].detail, "git push origin x");
    let t2 = waits(&mut h, &t.id).await;
    assert_eq!(t2.status, Status::NeedsYou);
    h.engine
        .answer_permission(
            t.id.clone(),
            waiting[0].id.clone(),
            PermissionDecision::Deny,
        )
        .await
        .unwrap();
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    for want in ["ran: ls", "denied: git push origin x", "ran: pwd"] {
        assert!(has_agent_text(&items, want), "{want}: {items:#?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_switch_resumes_a_closed_agent_once_for_all_that_waited() {
    let mut h = Harness::with(|o| o.permission_timeout = Duration::from_millis(500)).await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let t = thread_with(
        &mut h,
        &project,
        &account,
        Permission::Ask,
        &format!(
            "[[spawn-child:{}]][[ask-all:ls|pwd|whoami]]",
            fifo.path.display()
        ),
    )
    .await;
    h.until_items(&t.id, |i| (pending(i).len() == 3).then_some(()))
        .await;
    // Nobody answered in time: the agent and its whole process tree are gone.
    closed(reader).await;
    let t = waits(&mut h, &t.id).await;
    assert_eq!(t.status, Status::NeedsYou);
    h.engine
        .set_thread_permission(t.id.clone(), Permission::Full)
        .await
        .unwrap();
    h.until_note(&t.id, Note::Answered).await;
    let items = h.items(&t.id).await;
    let asked = requests(&items);
    assert_eq!(asked.len(), 3);
    assert!(
        asked
            .iter()
            .all(|r| r.decision == Some(PermissionDecision::Allow)),
        "{items:#?}"
    );
    // One new session, one message about all three: the fake answers a message with no
    // directive with "Done.", once per turn.
    let turns = agent_texts(&items).iter().filter(|t| *t == "Done.").count();
    assert_eq!(turns, 1, "{items:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_away_from_full_access_makes_the_next_requests_ask() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let t = thread_with(&mut h, &project, &account, Permission::Full, "[[say:hi]]").await;
    h.until_note(&t.id, Note::Answered).await;
    h.engine
        .set_thread_permission(t.id.clone(), Permission::Ask)
        .await
        .unwrap();
    h.engine
        .send_message(t.id.clone(), "[[ask:ls]]".into())
        .await
        .unwrap();
    let t = waits(&mut h, &t.id).await;
    assert_eq!(pending(&h.items(&t.id).await).len(), 1);
}

// ------------------------------------------------------------------------------ tasks

fn board(claude: &Account, codex: &Account) -> BoardConfig {
    let stage = |account: &Account, model: &str| StageConfig {
        selection: selection(account, model),
        reserve: None,
    };
    BoardConfig {
        stages: [
            (AgentStage::Searching, stage(codex, "gpt-6.3-astra")),
            (AgentStage::Planning, stage(claude, "opus")),
            (AgentStage::Implementation, stage(claude, "sonnet")),
            (AgentStage::Review, stage(codex, "gpt-6.3-astra")),
        ]
        .into_iter()
        .collect(),
        approve_plan: true,
        max_rounds: 3,
        draft_pr: false,
    }
}

async fn board_harness() -> (Harness, Project, tempfile::TempDir, tempfile::TempDir) {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "Claude").await;
    let codex = h.account(Provider::Codex, "Codex").await;
    h.engine
        .update_board(None, Some(board(&claude, &codex)))
        .await
        .unwrap();
    let (project, repo, origin) = h.project().await;
    (h, project, repo, origin)
}

async fn task(h: &Harness, project: &Project, script: Script) -> Thread {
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

async fn set_default(h: &Harness, permission: Permission) {
    let mut settings = h.engine.snapshot().await.unwrap().settings;
    settings.default_permission = permission;
    h.engine.update_settings(settings).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_starts_with_the_default_permission_of_the_settings() {
    let (h, project, _repo, _origin) = board_harness().await;
    // The default is full access; the settings can change it.
    let snapshot = h.engine.snapshot().await.unwrap();
    assert_eq!(snapshot.settings.default_permission, Permission::Full);
    let full = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "one".into(),
            description: String::new(),
            stage_models: Default::default(),
            queue: false,
        })
        .await
        .unwrap();
    assert_eq!(full.permission, Permission::Full);
    set_default(&h, Permission::Ask).await;
    let ask = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "two".into(),
            description: String::new(),
            stage_models: Default::default(),
            queue: false,
        })
        .await
        .unwrap();
    assert_eq!(ask.permission, Permission::Ask);
    // What a task already has stays.
    assert_eq!(h.thread(&full.id).await.permission, Permission::Full);
}

fn implementation_asks(command: &str) -> Script {
    Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!(
                "[[ask:{command}]][[write:out.txt:hello\n]]{}",
                json_block(IMPL)
            ),
        )
        .stage("review", &json_block(APPROVED))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_access_task_stops_for_the_plan_but_not_for_a_permission() {
    let (mut h, project, _repo, _origin) = board_harness().await;
    let t = task(&h, &project, implementation_asks("cargo test")).await;
    assert_eq!(t.permission, Permission::Full);
    // The plan still waits for a person.
    let t = h.until_note(&t.id, Note::PlanReady).await;
    assert_eq!(t.status, Status::NeedsYou);
    assert_eq!(t.permission, Permission::Full);
    h.engine.approve_plan(t.id.clone()).await.unwrap();
    // The command asked for in the implementation is answered by the core.
    let t = h.until_note(&t.id, Note::PrOpen { number: 7 }).await;
    let items = h.items(&t.id).await;
    assert!(has_agent_text(&items, "ran: cargo test"), "{items:#?}");
    assert!(requests(&items).is_empty(), "{items:#?}");
    assert!(!saw_waiting(&mut h.rx));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ask_task_still_waits_for_a_permission_in_the_implementation() {
    let (mut h, project, _repo, _origin) = board_harness().await;
    set_default(&h, Permission::Ask).await;
    let t = task(&h, &project, implementation_asks("cargo test")).await;
    assert_eq!(t.permission, Permission::Ask);
    h.until_note(&t.id, Note::PlanReady).await;
    h.engine.approve_plan(t.id.clone()).await.unwrap();
    let t = waits(&mut h, &t.id).await;
    assert_eq!(t.stage, Some(Stage::Implementation));
    // Switching the task to full access lets it go on to the PR.
    h.engine
        .set_thread_permission(t.id.clone(), Permission::Full)
        .await
        .unwrap();
    let t = h.until_note(&t.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(t.permission, Permission::Full);
    let items = h.items(&t.id).await;
    assert_eq!(
        requests(&items)
            .iter()
            .map(|r| r.decision)
            .collect::<Vec<_>>(),
        [Some(PermissionDecision::Allow)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_in_a_full_access_task_waits_for_the_user() {
    let (mut h, project, _repo, _origin) = board_harness().await;
    let t = task(&h, &project, implementation_asks("git push origin HEAD")).await;
    h.until_note(&t.id, Note::PlanReady).await;
    h.engine.approve_plan(t.id.clone()).await.unwrap();
    let t = waits(&mut h, &t.id).await;
    assert_eq!(t.stage, Some(Stage::Implementation));
    let waiting = pending(&h.items(&t.id).await);
    assert_eq!(waiting.len(), 1);
    h.engine
        .answer_permission(
            t.id.clone(),
            waiting[0].id.clone(),
            PermissionDecision::Deny,
        )
        .await
        .unwrap();
    h.until_note(&t.id, Note::PrOpen { number: 7 }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_stages_stay_read_only_with_full_access() {
    let (mut h, project, repo, _origin) = board_harness().await;
    // Searching (Codex) and Planning (Claude) try to run a command that would write.
    let script = Script::new()
        .stage(
            "searching",
            "[[ask:touch searched.txt]][[say:Found the place.]]",
        )
        .stage(
            "planning",
            &format!("[[ask:touch planned.txt]]{}", json_block(PLAN)),
        );
    let t = task(&h, &project, script).await;
    let t = h.until_note(&t.id, Note::PlanReady).await;
    let items = h.items(&t.id).await;
    assert!(requests(&items).is_empty(), "{items:#?}");
    assert!(
        has_agent_text(&items, "denied: touch searched.txt"),
        "{items:#?}"
    );
    assert!(
        has_agent_text(&items, "denied: touch planned.txt"),
        "{items:#?}"
    );
    let worktree = t.worktree.unwrap();
    for dir in [repo.path(), worktree.as_path()] {
        assert!(
            common::git(dir, &["status", "--porcelain"])
                .trim()
                .is_empty()
        );
        assert!(!dir.join("searched.txt").exists() && !dir.join("planned.txt").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_sandboxed_stages_get_git_that_refuses_to_push() {
    let (mut h, project, _repo, origin) = board_harness().await;
    let script = Script::new()
        .stage(
            "searching",
            "[[echo-env:GIT_CONFIG_COUNT]][[say:Found the place.]]",
        )
        .stage(
            "planning",
            &format!("[[echo-env:GIT_CONFIG_COUNT]]{}", json_block(PLAN)),
        )
        .stage(
            "implementation",
            &format!(
                "[[echo-env:GIT_CONFIG_COUNT]][[write:out.txt:hello\n]]{}",
                json_block(IMPL)
            ),
        )
        .stage(
            "review",
            &format!("[[echo-env:GIT_CONFIG_COUNT]]{}", json_block(APPROVED)),
        );
    let t = task(&h, &project, script).await;
    h.until_note(&t.id, Note::PlanReady).await;
    h.engine.approve_plan(t.id.clone()).await.unwrap();
    // The core's own push of the branch is not touched by it.
    let t = h.until_note(&t.id, Note::PrOpen { number: 7 }).await;
    let branch = t.branch.clone().unwrap();
    let remote = common::git(origin.path(), &["branch", "--list", &branch]);
    assert!(remote.contains(&branch), "{remote}");
    let counts: Vec<String> = agent_texts(&h.items(&t.id).await)
        .into_iter()
        .filter(|t| t.starts_with("GIT_CONFIG_COUNT="))
        .collect();
    // Searching (Codex, read-only), planning (Claude, read-only), implementation (Claude,
    // sandboxed), review (Codex, sandboxed): the last two have it.
    assert_eq!(
        counts,
        [
            "GIT_CONFIG_COUNT=",
            "GIT_CONFIG_COUNT=",
            "GIT_CONFIG_COUNT=10",
            "GIT_CONFIG_COUNT=10"
        ]
    );
    assert!(!saw_waiting(&mut h.rx));
}
