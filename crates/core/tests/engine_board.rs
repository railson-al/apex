#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The board: stages, approval, rounds, PRs, reserve accounts and moving by hand.

mod engine_support;

use apex_core::model::*;
use engine_support::*;

fn rules(stages: [(AgentStage, &Account, &str); 4], max_rounds: u32) -> BoardConfig {
    BoardConfig {
        stages: stages
            .into_iter()
            .map(|(stage, account, model)| {
                (
                    stage,
                    StageConfig {
                        selection: selection(account, model),
                        reserve: None,
                    },
                )
            })
            .collect(),
        approve_plan: true,
        max_rounds,
        draft_pr: false,
    }
}

/// Two accounts, one per provider: Codex searches and reviews, Claude plans and writes.
async fn both(h: &mut Harness) -> (Account, Account) {
    let claude = h.account(Provider::Claude, "Claude").await;
    let codex = h.account(Provider::Codex, "Codex").await;
    let board = rules(
        [
            (AgentStage::Searching, &codex, "gpt-6.3-astra"),
            (AgentStage::Planning, &claude, "opus"),
            (AgentStage::Implementation, &claude, "sonnet"),
            (AgentStage::Review, &codex, "gpt-6.3-astra"),
        ],
        3,
    );
    h.engine.update_board(None, Some(board)).await.unwrap();
    (claude, codex)
}

async fn new_task(h: &mut Harness, project: &Project, script: Script) -> Thread {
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

#[tokio::test(flavor = "multi_thread")]
async fn a_task_goes_from_todo_to_an_open_pr_with_two_providers() {
    let mut h = Harness::new().await;
    let (claude, codex) = both(&mut h).await;
    let (project, repo, origin) = h.project().await;
    let task = new_task(&mut h, &project, happy_script()).await;
    assert_eq!(task.stage, Some(Stage::Todo));

    // Planning ends at the decision: the plan waits for approval.
    let task = h.until_note(&task.id, Note::PlanReady).await;
    assert_eq!(task.stage, Some(Stage::Planning));
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.plan.as_ref().unwrap().steps, ["write the file"]);
    assert_eq!(task.research.as_deref(), Some("Found the place."));
    // Nothing before the approval changed a file, in the project or in the worktree.
    let worktree = task.worktree.clone().unwrap();
    assert!(
        common::git(repo.path(), &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
    assert!(
        common::git(&worktree, &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
    assert!(task.branch.as_deref().unwrap().starts_with("apex/"));

    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.stage, Some(Stage::Done));
    assert_eq!(task.status, Status::NeedsYou);
    let pr = task.pr.as_ref().unwrap();
    assert_eq!(pr.number, 7);
    assert_eq!(pr.reviewed_by, Some(Provider::Codex));

    // Each stage was a new session on the account of its rules: Codex searched and
    // reviewed, Claude planned and wrote.
    let items = h.items(&task.id).await;
    let starts: Vec<_> = items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::StageStart { stage, selection } => {
                Some((*stage, selection.account_id.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        [
            (AgentStage::Searching, codex.id.clone()),
            (AgentStage::Planning, claude.id.clone()),
            (AgentStage::Implementation, claude.id.clone()),
            (AgentStage::Review, codex.id.clone()),
        ]
    );
    assert!(
        items
            .iter()
            .any(|i| matches!(i.body, ItemBody::Plan { .. }))
    );
    // The JSON block is not part of the conversation.
    assert!(agent_texts(&items).iter().all(|t| !t.contains("```json")));
    // The core committed the work and pushed the branch; the PR text has plan and review.
    let log = common::git(&worktree, &["log", "--format=%s", "main..HEAD"]);
    assert_eq!(log.trim(), "feat: add out.txt");
    let branch = task.branch.clone().unwrap();
    let remote = common::git(origin.path(), &["branch", "--list", &branch]);
    assert!(remote.contains(&branch), "{remote}");
    let body = h.bins.gh_body();
    assert!(
        body.contains("write the file") && body.contains("looks good"),
        "{body}"
    );
    assert!(
        common::git(repo.path(), &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
    assert_eq!(h.account_of(&claude.id).await.in_use, 0);
}

fn stage_starts(items: &[Item], stage: AgentStage) -> Vec<AccountId> {
    items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::StageStart {
                stage: s,
                selection,
            } if *s == stage => Some(selection.account_id.clone()),
            _ => None,
        })
        .collect()
}

fn script_until_review() -> Script {
    Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!("[[write:out.txt:hello\n]]{}", json_block(IMPL)),
        )
}

#[tokio::test(flavor = "multi_thread")]
async fn review_sends_the_task_back_until_the_limit_then_waits_for_the_user() {
    let mut h = Harness::new().await;
    let (claude, codex) = both(&mut h).await;
    let board = rules(
        [
            (AgentStage::Searching, &claude, "sonnet"),
            (AgentStage::Planning, &claude, "opus"),
            (AgentStage::Implementation, &claude, "sonnet"),
            (AgentStage::Review, &codex, "gpt-6.3-astra"),
        ],
        2,
    );
    h.engine.update_board(None, Some(board)).await.unwrap();
    let (project, _repo, _origin) = h.project().await;
    let script = script_until_review().stage("review", &json_block(REJECTED));
    let task = new_task(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let stopped = h
        .until_note(&task.id, Note::TooManyRounds { rounds: 2 })
        .await;
    assert_eq!(stopped.status, Status::NeedsYou);
    assert_eq!(stopped.stage, Some(Stage::Review));
    assert_eq!(stopped.review_rounds, 2);
    let items = h.items(&task.id).await;
    assert_eq!(stage_starts(&items, AgentStage::Implementation).len(), 3);
    assert_eq!(stage_starts(&items, AgentStage::Review).len(), 3);
    assert_eq!(h.account_of(&claude.id).await.in_use, 0);

    // Resuming allows one more round, then it stops again.
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    h.until_thread(&task.id, |t| {
        t.status == Status::Running || t.status == Status::Queued
    })
    .await;
    h.until_note(&task.id, Note::TooManyRounds { rounds: 2 })
        .await;
    let items = h.items(&task.id).await;
    assert_eq!(stage_starts(&items, AgentStage::Implementation).len(), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_review_returns_the_task_once_then_the_pr_opens() {
    let mut h = Harness::new().await;
    let (claude, _codex) = both(&mut h).await;
    let board = rules(
        [
            (AgentStage::Searching, &claude, "sonnet"),
            (AgentStage::Planning, &claude, "opus"),
            (AgentStage::Implementation, &claude, "sonnet"),
            (AgentStage::Review, &claude, "opus"),
        ],
        3,
    );
    h.engine.update_board(None, Some(board)).await.unwrap();
    let (project, _repo, _origin) = h.project().await;
    let script = script_until_review()
        .round("review", 1, &json_block(REJECTED))
        .round("review", 2, &json_block(APPROVED));
    let task = new_task(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.review_rounds, 1);
    let items = h.items(&task.id).await;
    assert_eq!(stage_starts(&items, AgentStage::Implementation).len(), 2);
    assert_eq!(stage_starts(&items, AgentStage::Review).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_change_continues_planning_and_replaces_the_plan() {
    let mut h = Harness::new().await;
    let (claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let _ = claude;
    let task = new_task(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    let new_plan = r#"{"steps":["a better step"],"files":[],"tests":[]}"#;
    h.engine
        .request_plan_change(task.id.clone(), json_block(new_plan))
        .await
        .unwrap();
    let task = h
        .until_thread(&task.id, |t| {
            t.note == Note::PlanReady
                && t.plan
                    .as_ref()
                    .is_some_and(|p| p.steps == ["a better step"])
        })
        .await;
    assert_eq!(task.stage, Some(Stage::Planning));
    let items = h.items(&task.id).await;
    let plans = items
        .iter()
        .filter(|i| matches!(i.body, ItemBody::Plan { .. }))
        .count();
    assert_eq!(plans, 2);
    // Only the request is in the conversation; the same session continued.
    assert_eq!(stage_starts(&items, AgentStage::Planning).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_without_the_json_block_gets_one_retry_in_the_same_session() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let good = format!("Done.\n```json\n{PLAN}\n```");
    let script = Script::new()
        .stage("searching", "[[say:Found it.]]")
        .stage("planning", &format!("[[say:no json here]][[next:{good}]]"));
    let task = new_task(&mut h, &project, script).await;
    let task = h.until_note(&task.id, Note::PlanReady).await;
    assert!(task.plan.is_some());
    let items = h.items(&task.id).await;
    assert_eq!(stage_starts(&items, AgentStage::Planning).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_bad_answers_fail_the_stage_with_a_message() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let script = Script::new()
        .stage("searching", "[[say:Found it.]]")
        .stage("planning", "[[say:no json here]]");
    let task = new_task(&mut h, &project, script).await;
    let task = h
        .until_thread(&task.id, |t| t.status == Status::Failed)
        .await;
    assert_eq!(task.stage, Some(Stage::Planning));
    let Note::Failed { message } = &task.note else {
        panic!("{:?}", task.note)
    };
    assert!(message.contains("expected result"), "{message}");
    let items = h.items(&task.id).await;
    assert!(matches!(items.last().unwrap().body, ItemBody::Error { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_implementation_with_nothing_to_commit_fails_clearly() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let script = Script::new()
        .stage("searching", "[[say:Found it.]]")
        .stage("planning", &json_block(PLAN))
        .stage("implementation", &json_block(IMPL));
    let task = new_task(&mut h, &project, script).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h
        .until_thread(&task.id, |t| t.status == Status::Failed)
        .await;
    assert_eq!(task.stage, Some(Stage::Implementation));
    let Note::Failed { message } = &task.note else {
        panic!("{:?}", task.note)
    };
    assert!(message.contains("nothing to commit"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_is_gone_stops_the_task_and_asks() {
    let mut h = Harness::new().await;
    let (claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let mut stage_models = std::collections::BTreeMap::new();
    stage_models.insert(AgentStage::Searching, selection(&claude, "ghost-model"));
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "t".into(),
            description: String::new(),
            stage_models,
            queue: true,
        })
        .await
        .unwrap();
    let task = h
        .until_thread(&task.id, |t| t.status == Status::Failed)
        .await;
    let Note::Failed { message } = &task.note else {
        panic!("{:?}", task.note)
    };
    assert!(
        message.contains("ghost-model") && message.contains("no longer available"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_by_hand_skips_forward_and_discards_going_back() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, repo, _origin) = h.project().await;
    // The backlog keeps a task still.
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "Add out file".into(),
            description: happy_script().build(),
            stage_models: Default::default(),
            queue: false,
        })
        .await
        .unwrap();
    assert_eq!(task.stage, Some(Stage::Backlog));
    assert_eq!(task.status, Status::NeedsYou);
    // Done cannot be reached by hand.
    assert!(
        h.engine
            .move_task(task.id.clone(), Stage::Done, None)
            .await
            .is_err()
    );
    // Skipping straight to Implementation needs no approval.
    h.engine
        .move_task(task.id.clone(), Stage::Implementation, None)
        .await
        .unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert!(task.plan.is_none() && task.research.is_none());
    // Moving back discards the outputs and keeps the worktree and the branch.
    let worktree = task.worktree.clone().unwrap();
    h.engine
        .move_task(task.id.clone(), Stage::Backlog, None)
        .await
        .unwrap();
    let task = h.thread(&task.id).await;
    assert_eq!(task.stage, Some(Stage::Backlog));
    assert_eq!(task.worktree.as_ref(), Some(&worktree));
    assert!(worktree.exists());
    assert!(task.branch.is_some());
    // From there it runs the whole way, with the plan to approve.
    h.engine
        .move_task(task.id.clone(), Stage::Todo, None)
        .await
        .unwrap();
    let task = h.until_note(&task.id, Note::PlanReady).await;
    assert!(task.plan.is_some() && task.research.is_some());
    // Going back to Searching throws the plan away and starts again.
    h.engine
        .move_task(task.id.clone(), Stage::Searching, None)
        .await
        .unwrap();
    h.until_note(&task.id, Note::PlanReady).await;
    assert!(
        common::git(repo.path(), &["status", "--porcelain"])
            .trim()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_a_running_task_stops_its_agent_and_the_same_column_reorders() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let fifo = Fifo::new();
    let reader = fifo.reader();
    let script = Script::new().stage(
        "searching",
        &format!("[[spawn-child:{}]][[hang]]", fifo.path.display()),
    );
    let task = new_task(&mut h, &project, script).await;
    h.until_thread(&task.id, |t| {
        t.stage == Some(Stage::Searching) && matches!(t.note, Note::Working { .. })
    })
    .await;
    h.until_items(&task.id, |i| child_pid(i).map(|_| ())).await;
    assert_eq!(h.engine.running_agents(), 1);
    h.engine
        .move_task(task.id.clone(), Stage::Backlog, Some(5.0))
        .await
        .unwrap();
    // The agent and what it started are gone.
    closed(reader).await;
    let task = h.thread(&task.id).await;
    assert_eq!(task.stage, Some(Stage::Backlog));
    assert_eq!(task.position, 5.0);
    assert_eq!(h.engine.running_agents(), 0);
    // Same column: only the order changes.
    h.engine
        .move_task(task.id.clone(), Stage::Backlog, Some(1.5))
        .await
        .unwrap();
    assert_eq!(h.thread(&task.id).await.position, 1.5);
}

fn board_of(main: &Account, reserve: Option<&Account>) -> BoardConfig {
    let mut board = rules(
        [
            (AgentStage::Searching, main, "sonnet"),
            (AgentStage::Planning, main, "opus"),
            (AgentStage::Implementation, main, "sonnet"),
            (AgentStage::Review, main, "sonnet"),
        ],
        3,
    );
    if let Some(reserve) = reserve {
        for config in board.stages.values_mut() {
            config.reserve = Some(selection(reserve, "sonnet"));
        }
    }
    board
}

fn epoch_in(seconds: u64) -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + seconds
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_sends_the_stage_to_the_reserve_account() {
    let mut h = Harness::new().await;
    let main = h.account(Provider::Claude, "Main").await;
    let reserve = h.account(Provider::Claude, "Reserve").await;
    h.engine
        .update_board(None, Some(board_of(&main, Some(&reserve))))
        .await
        .unwrap();
    let (project, _repo, _origin) = h.project().await;
    let marker = tempfile::TempDir::new().unwrap();
    let script = Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage(
            "planning",
            &format!(
                "[[once:{}]][[limit]][[only:]]{}",
                marker.path().join("m").display(),
                json_block(PLAN)
            ),
        );
    let task = new_task(&mut h, &project, script).await;
    let task = h.until_note(&task.id, Note::PlanReady).await;
    let items = h.items(&task.id).await;
    let planning = stage_starts(&items, AgentStage::Planning);
    assert_eq!(planning.first(), Some(&main.id));
    assert_eq!(planning.last(), Some(&reserve.id), "{planning:?}");
    assert!(matches!(
        h.account_of(&main.id).await.state,
        AccountState::Limited { .. }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_reserve_the_task_waits_for_the_limit_to_end() {
    let mut h = Harness::new().await;
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board_of(&main, None)))
        .await
        .unwrap();
    let (project, _repo, _origin) = h.project().await;
    let marker = tempfile::TempDir::new().unwrap();
    let script = Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage(
            "planning",
            &format!(
                "[[once:{}]][[limit:{}]][[only:]]{}",
                marker.path().join("m").display(),
                epoch_in(2),
                json_block(PLAN)
            ),
        );
    let task = new_task(&mut h, &project, script).await;
    let waiting = h
        .until_thread(&task.id, |t| matches!(t.note, Note::WaitingAccount { .. }))
        .await;
    assert_eq!(waiting.status, Status::Queued);
    // The engine's own timer brings the account back; nobody asks.
    let task = h.until_note(&task.id, Note::PlanReady).await;
    assert_eq!(task.stage, Some(Stage::Planning));
    assert_eq!(h.account_of(&main.id).await.state, AccountState::Ready);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_cut_short_by_closing_the_app_can_be_resumed() {
    let mut h = Harness::new().await;
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board_of(&main, None)))
        .await
        .unwrap();
    let (project, _repo, _origin) = h.project().await;
    let marker = tempfile::TempDir::new().unwrap();
    let script = Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage(
            "planning",
            &format!(
                "[[say:thinking]][[once:{}]][[hang]][[only:]]{}",
                marker.path().join("m").display(),
                json_block(PLAN)
            ),
        );
    let task = new_task(&mut h, &project, script).await;
    h.until_items(&task.id, |i| has_agent_text(i, "thinking").then_some(()))
        .await;
    h.engine.shutdown().await;
    h.reopen(|_| {}).await;
    let task = h.thread(&task.id).await;
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.note, Note::Interrupted);
    assert_eq!(task.stage, Some(Stage::Planning));
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    // The stage goes on in the same session, told to continue. (The fake agent only
    // answers "Done." to that, with no plan, so the stage then fails for lack of one.)
    h.until_items(&task.id, |i| has_agent_text(i, "Done.").then_some(()))
        .await;
    let task = h
        .until_thread(&task.id, |t| t.status != Status::Running)
        .await;
    assert_ne!(task.note, Note::Interrupted);
}

async fn open_pr(h: &mut Harness) -> (Thread, tempfile::TempDir, tempfile::TempDir) {
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board_of(&main, None)))
        .await
        .unwrap();
    let (project, repo, origin) = h.project().await;
    let task = new_task(h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    (task, repo, origin)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_merged_on_github_is_finished_and_its_worktree_removed() {
    let mut h = Harness::new().await;
    let (task, _repo, _origin) = open_pr(&mut h).await;
    let worktree = task.worktree.clone().unwrap();
    assert!(worktree.exists());
    h.bins.gh_set("pr-state", "MERGED");
    let pr = h.engine.pr_refresh(task.id.clone()).await.unwrap().unwrap();
    assert_eq!(pr.state, PrState::Merged);
    let task = h.thread(&task.id).await;
    assert_eq!(task.status, Status::Done);
    assert_eq!(task.note, Note::PrMerged { number: 7 });
    assert!(
        !worktree.exists(),
        "a clean worktree of a merged task is removed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn merging_from_the_app_keeps_a_worktree_that_has_changes() {
    let mut h = Harness::new().await;
    let (task, _repo, _origin) = open_pr(&mut h).await;
    let worktree = task.worktree.clone().unwrap();
    std::fs::write(worktree.join("scratch.txt"), "mine").unwrap();
    h.engine.merge_pr(task.id.clone()).await.unwrap();
    let task = h.thread(&task.id).await;
    assert_eq!(task.status, Status::Done);
    assert_eq!(
        task.note,
        Note::WorktreeKept {
            path: worktree.clone()
        }
    );
    assert!(worktree.join("scratch.txt").exists());
    assert!(h.bins.gh_calls().contains("pr merge"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_push_or_pr_waits_for_the_user_and_resume_tries_again() {
    let mut h = Harness::new().await;
    let main = h.account(Provider::Claude, "Main").await;
    h.engine
        .update_board(None, Some(board_of(&main, None)))
        .await
        .unwrap();
    let (project, _repo, _origin) = h.project().await;
    let task = new_task(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    // GitHub is not logged in when the work is done.
    std::fs::create_dir_all(&h.bins.gh_state).unwrap();
    std::fs::write(h.bins.gh_state.join("logged-out"), "").unwrap();
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let failed = h
        .until_thread(&task.id, |t| t.status == Status::Failed)
        .await;
    assert!(
        matches!(failed.note, Note::Failed { .. }),
        "{:?}",
        failed.note
    );
    assert_eq!(failed.stage, Some(Stage::Done).or(failed.stage));
    std::fs::remove_file(h.bins.gh_state.join("logged-out")).unwrap();
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    // The commit made the first time is not made twice.
    let log = common::git(
        &task.worktree.clone().unwrap(),
        &["log", "--format=%s", "main..HEAD"],
    );
    assert_eq!(log.trim(), "feat: add out.txt");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_is_working_again_cannot_merge_its_old_pr() {
    let mut h = Harness::new().await;
    let (task, _repo, _origin) = open_pr(&mut h).await;
    // The returned task works on a new version while the old PR is still open on GitHub.
    h.engine
        .return_task(task.id.clone(), Some("[[hang]]".into()))
        .await
        .unwrap();
    let working = h
        .until_thread(&task.id, |t| {
            t.status == Status::Running && t.stage == Some(Stage::Implementation)
        })
        .await;
    assert!(working.pr.is_some());
    let err = h.engine.merge_pr(task.id.clone()).await.unwrap_err();
    assert!(matches!(err, apex_core::Error::Invalid(_)), "{err}");
    assert!(!h.bins.gh_calls().contains("pr merge"));
    h.engine.stop_thread(task.id.clone()).await.unwrap();
}

fn last_start(items: &[Item], stage: AgentStage) -> Selection {
    items
        .iter()
        .rev()
        .find_map(|i| match &i.body {
            ItemBody::StageStart {
                stage: s,
                selection,
            } if *s == stage => Some(selection.clone()),
            _ => None,
        })
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_picked_in_a_task_is_the_one_its_next_run_uses() {
    let mut h = Harness::new().await;
    let (claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let task = new_task(&mut h, &project, happy_script()).await;
    h.until_note(&task.id, Note::PlanReady).await;
    // Waiting for the plan: the next run is Planning, which the rules give to Claude Opus.
    let waiting = h.thread(&task.id).await;
    assert_eq!(waiting.selection, selection(&claude, "opus"));
    h.engine.approve_plan(task.id.clone()).await.unwrap();
    let task = h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    // In Done the next run is the one a message starts: Implementation, not the Review
    // that ran last. The picker shows what will really be used.
    assert_eq!(task.selection, selection(&claude, "sonnet"));
    assert!(task.stage_models.is_empty());

    // Choosing a model sets it for that stage of this task, and the run that follows uses it.
    let picked = selection(&claude, "opus");
    h.engine
        .set_thread_selection(task.id.clone(), picked.clone())
        .await
        .unwrap();
    let task = h.thread(&task.id).await;
    assert_eq!(task.selection, picked);
    assert_eq!(
        task.stage_models.get(&AgentStage::Implementation),
        Some(&picked)
    );
    assert_eq!(task.stage_models.len(), 1);
    h.engine
        .return_task(task.id.clone(), Some("[[hang]]".into()))
        .await
        .unwrap();
    // The returned stage is the second Implementation of the task.
    let items = h
        .until_items(&task.id, |items| {
            let starts = items
                .iter()
                .filter(|i| {
                    matches!(&i.body, ItemBody::StageStart { stage, .. } if *stage == AgentStage::Implementation)
                })
                .count();
            (starts == 2).then(|| items.to_vec())
        })
        .await;
    assert_eq!(last_start(&items, AgentStage::Implementation), picked);
    h.engine.stop_thread(task.id.clone()).await.unwrap();
    // Stopped, the next run (Resume) is the same stage, with the same model.
    let task = h.until_note(&task.id, Note::StoppedByUser).await;
    assert_eq!(task.selection, picked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_has_not_started_takes_the_model_for_its_first_stage() {
    let mut h = Harness::new().await;
    let (_claude, codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let task = h
        .engine
        .create_task(NewTask {
            project_id: project.id.clone(),
            title: "later".into(),
            description: String::new(),
            stage_models: Default::default(),
            queue: false,
        })
        .await
        .unwrap();
    let picked = Selection {
        effort: Some("high".into()),
        ..selection(&codex, "gpt-6.3-astra")
    };
    h.engine
        .set_thread_selection(task.id.clone(), picked.clone())
        .await
        .unwrap();
    let task = h.thread(&task.id).await;
    assert_eq!(task.stage_models.get(&AgentStage::Searching), Some(&picked));
    assert_eq!(task.selection, picked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_loose_thread_keeps_only_its_own_selection() {
    let mut h = Harness::new().await;
    let account = h.account(Provider::Claude, "Main").await;
    let (project, _repo, _origin) = h.project().await;
    let thread = h.new_thread(&project, &account, "sonnet", "").await;
    let picked = selection(&account, "opus");
    h.engine
        .set_thread_selection(thread.id.clone(), picked.clone())
        .await
        .unwrap();
    let thread = h.thread(&thread.id).await;
    assert_eq!(thread.selection, picked);
    assert!(thread.stage_models.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_task_follows_a_change_of_the_project_rules() {
    let mut h = Harness::new().await;
    let (claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let task = new_task(&mut h, &project, happy_script()).await;
    let task = h.until_note(&task.id, Note::PlanReady).await;
    assert_eq!(task.selection, selection(&claude, "opus"));
    let mut board = h.engine.snapshot().await.unwrap().board.unwrap();
    board
        .stages
        .get_mut(&AgentStage::Planning)
        .unwrap()
        .selection = selection(&claude, "sonnet");
    h.engine.update_board(None, Some(board)).await.unwrap();
    assert_eq!(
        h.thread(&task.id).await.selection,
        selection(&claude, "sonnet")
    );
}

/// A repository that cannot take a task yet: nothing may run, and nothing is made in it.
async fn not_ready(h: &mut Harness, project: &Project, missing: Missing) -> Thread {
    let task = new_task(h, project, happy_script()).await;
    let task = h.until_note(&task.id, Note::NotReady { missing }).await;
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.stage, Some(Stage::Todo));
    // No agent ran, no slot was used, no worktree or branch was made.
    assert!(task.worktree.is_none() && task.branch.is_none());
    assert!(h.items(&task.id).await.is_empty());
    assert_eq!(h.engine.running_agents(), 0);
    task
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_without_a_remote_waits_before_any_agent_runs() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let repo = common::repo();
    let project = h.project_at(repo.path()).await;
    let task = not_ready(&mut h, &project, Missing::Remote).await;
    // Once the remote exists and has the branch the worktree starts from, Resume runs the task.
    let _origin = common::add_remote(repo.path());
    common::git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    h.until_note(&task.id, Note::PlanReady).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_without_a_commit_waits_before_any_agent_runs() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let repo = common::empty_repo();
    let _origin = common::add_remote(repo.path());
    let project = h.project_at(repo.path()).await;
    let task = not_ready(&mut h, &project, Missing::Commit).await;
    std::fs::write(repo.path().join("README.md"), "hello\n").unwrap();
    common::git(repo.path(), &["add", "-A"]);
    common::git(repo.path(), &["commit", "-q", "-m", "first"]);
    common::git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    h.until_note(&task.id, Note::PlanReady).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_gh_waits_before_any_agent_runs() {
    let mut h = Harness::new().await;
    let (_claude, _codex) = both(&mut h).await;
    let (project, _repo, _origin) = h.project().await;
    let mut settings = h.engine.snapshot().await.unwrap().settings;
    let good = settings
        .program_paths
        .insert("gh".into(), h.bins.dir.path().join("no-such-gh"));
    h.engine.update_settings(settings.clone()).await.unwrap();
    let task = not_ready(&mut h, &project, Missing::Gh).await;
    settings
        .program_paths
        .extend(good.map(|p| ("gh".to_owned(), p)));
    h.engine.update_settings(settings).await.unwrap();
    h.engine.resume_thread(task.id.clone()).await.unwrap();
    h.until_note(&task.id, Note::PlanReady).await;
}
