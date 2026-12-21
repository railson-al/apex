#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What Review may hold against a change, what it hands to the user instead (manual checks),
//! and the user taking a task on after Review stopped it.

mod engine_support;

use apex_core::model::*;
use engine_support::*;

const CHECKS: &str = r#""manual_checks":["Run the connection test against the real Pluggy account","Open the page in a browser"]"#;

fn approved_with_checks() -> String {
    format!(r#"{{"approved":true,"problems":[],{CHECKS},"summary":"code is right"}}"#)
}

fn rejected_with_checks() -> String {
    format!(r#"{{"approved":false,"problems":["add a newline"],{CHECKS},"summary":"not yet"}}"#)
}

fn board(main: &Account, max_rounds: u32) -> BoardConfig {
    BoardConfig {
        stages: [
            (AgentStage::Searching, "sonnet"),
            (AgentStage::Planning, "opus"),
            (AgentStage::Implementation, "sonnet"),
            (AgentStage::Review, "sonnet"),
        ]
        .into_iter()
        .map(|(stage, model)| {
            (
                stage,
                StageConfig {
                    selection: selection(main, model),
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

fn script_until_review() -> Script {
    Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!("[[write:out.txt:hello\n]]{}", json_block(IMPL)),
        )
}

struct Setup {
    h: Harness,
    project: Project,
    _repo: tempfile::TempDir,
    origin: tempfile::TempDir,
}

async fn setup(max_rounds: u32, draft: bool) -> Setup {
    let mut h = Harness::new().await;
    let claude = h.account(Provider::Claude, "Claude").await;
    let mut rules = board(&claude, max_rounds);
    rules.draft_pr = draft;
    h.engine.update_board(None, Some(rules)).await.unwrap();
    let (project, repo, origin) = h.project().await;
    Setup {
        h,
        project,
        _repo: repo,
        origin,
    }
}

async fn run(s: &mut Setup, script: Script) -> Thread {
    let task =
        s.h.engine
            .create_task(NewTask {
                project_id: s.project.id.clone(),
                title: "Add out file".into(),
                description: script.build(),
                stage_models: Default::default(),
                queue: true,
            })
            .await
            .unwrap();
    s.h.until_note(&task.id, Note::PlanReady).await;
    s.h.engine.approve_plan(task.id.clone()).await.unwrap();
    task
}

/// A task that Review rejected until the limit, with manual checks on every round.
async fn too_many_rounds(s: &mut Setup) -> Thread {
    let script = script_until_review().stage("review", &json_block(&rejected_with_checks()));
    let task = run(s, script).await;
    s.h.until_note(&task.id, Note::TooManyRounds { rounds: 2 })
        .await
}

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_with_manual_checks_approves_and_the_pr_has_the_checklist() {
    let mut s = setup(3, false).await;
    let script = script_until_review().stage("review", &json_block(&approved_with_checks()));
    let task = run(&mut s, script).await;
    let task = s.h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    assert_eq!(task.stage, Some(Stage::Done));
    // The UI reads the checks from the task.
    let review = task.review.clone().unwrap();
    assert_eq!(review.verdict, ReviewVerdict::Approved);
    assert_eq!(review.summary, "code is right");
    assert_eq!(
        review.manual_checks,
        [
            "Run the connection test against the real Pluggy account",
            "Open the page in a browser"
        ]
    );
    // And the PR lists them to tick, after the review.
    let body = s.h.bins.gh_body();
    assert!(
        body.contains("## To verify manually")
            && body.contains("- [ ] Run the connection test against the real Pluggy account\n")
            && body.contains("- [ ] Open the page in a browser\n"),
        "{body}"
    );
    assert!(
        body.find("## Review\n").unwrap() < body.find("## To verify manually").unwrap(),
        "{body}"
    );
    assert!(!body.contains("open points"), "{body}");
    // They are for the user, not for an agent: nothing they said is in the review text the
    // next stages (and the PR panel) read.
    let summary = task.pr.unwrap().review_summary.unwrap();
    assert!(!summary.contains("Pluggy"), "{summary}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_in_the_old_format_still_approves_with_no_checklist() {
    let mut s = setup(3, false).await;
    // APPROVED has no `manual_checks` at all, as every review before them.
    let task = run(
        &mut s,
        script_until_review().stage("review", &json_block(APPROVED)),
    )
    .await;
    let task = s.h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    let review = task.review.unwrap();
    assert_eq!(review.verdict, ReviewVerdict::Approved);
    assert!(review.manual_checks.is_empty());
    let body = s.h.bins.gh_body();
    assert!(
        body.contains("looks good") && !body.contains("To verify manually"),
        "{body}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_manual_checks_never_reach_the_implementation_that_answers_the_review() {
    let mut s = setup(3, false).await;
    // Round 2 of Implementation shows the prompt it got (before its answer, whose last json
    // block is the one that counts).
    let script = Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .round(
            "implementation",
            1,
            &format!("[[write:out.txt:hello\n]]{}", json_block(IMPL)),
        )
        .round(
            "implementation",
            2,
            &format!(
                "[[write:out.txt:hello\n\n]][[show-prompt]]{}",
                json_block(IMPL)
            ),
        )
        .round("review", 1, &json_block(&rejected_with_checks()))
        .round("review", 2, &json_block(&approved_with_checks()));
    let task = run(&mut s, script).await;
    s.h.until_note(&task.id, Note::PrOpen { number: 7 }).await;
    let items = s.h.items(&task.id).await;
    let shown = agent_texts(&items)
        .into_iter()
        .find(|t| t.starts_with("prompt: "))
        .unwrap();
    // The task description, which holds this whole script, comes first; what the engine
    // added is everything after it.
    let (_, prompt) = shown.split_once("\n## Research\n").unwrap();
    // It got the problem, and was told what is not its job...
    assert!(
        prompt.contains("## Latest review\nNot approved.\nnot yet\nProblems:\n- add a newline"),
        "{prompt}"
    );
    assert!(prompt.contains("the user does that by hand"), "{prompt}");
    // ...and nothing of the manual checks.
    assert!(
        !prompt.contains("Pluggy") && !prompt.contains("browser"),
        "{prompt}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_after_too_many_rounds_opens_the_pr_with_the_open_points() {
    let mut s = setup(2, true).await;
    let stopped = too_many_rounds(&mut s).await;
    assert_eq!(stopped.stage, Some(Stage::Review));
    assert_eq!(stopped.status, Status::NeedsYou);
    // What the UI shows to decide on: the last review, with its problems and checks.
    let review = stopped.review.clone().unwrap();
    assert_eq!(review.verdict, ReviewVerdict::Rejected);
    assert_eq!(review.problems, ["add a newline"]);
    assert_eq!(review.manual_checks.len(), 2);
    assert!(stopped.pr.is_none());

    s.h.engine.approve_review(stopped.id.clone()).await.unwrap();
    let task =
        s.h.until_note(&stopped.id, Note::PrOpen { number: 7 })
            .await;
    assert_eq!(task.stage, Some(Stage::Done));
    assert_eq!(task.status, Status::NeedsYou);
    assert_eq!(task.review.unwrap().verdict, ReviewVerdict::ApprovedAnyway);
    // The core pushed the task's branch, and the PR is a draft when the rules say so.
    let branch = task.branch.clone().unwrap();
    assert!(
        common::git(s.origin.path(), &["branch", "--list", &branch]).contains(&branch),
        "the branch was not pushed"
    );
    let calls = s.h.bins.gh_calls();
    assert_eq!(count(&calls, "pr create"), 1, "{calls}");
    assert!(calls.contains("--draft"), "{calls}");
    // The PR says it was not approved, what is still open, and what to check by hand.
    let body = s.h.bins.gh_body();
    assert!(
        body.contains("## Review not approved: open points"),
        "{body}"
    );
    assert!(body.contains("approved anyway by the user"), "{body}");
    assert!(body.contains("not yet\n\n- add a newline\n"), "{body}");
    assert!(
        body.contains("## To verify manually")
            && body.contains("- [ ] Run the connection test against the real Pluggy account"),
        "{body}"
    );
    assert!(!body.contains("## Review\n"), "{body}");
    // The conversation says so too, once, after the last review.
    let items = s.h.items(&task.id).await;
    let said: Vec<_> = items
        .iter()
        .filter(|i| i.body == ItemBody::ApprovedAnyway)
        .collect();
    assert_eq!(said.len(), 1);
    assert!(
        said[0].seq
            > items
                .iter()
                .filter(|i| matches!(
                    i.body,
                    ItemBody::StageStart {
                        stage: AgentStage::Review,
                        ..
                    }
                ))
                .map(|i| i.seq)
                .max()
                .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_approval_is_refused_and_opens_no_second_pr() {
    let mut s = setup(2, false).await;
    let stopped = too_many_rounds(&mut s).await;
    // Two clicks at once: whichever comes second finds the task already publishing.
    let (a, b) = tokio::join!(
        s.h.engine.approve_review(stopped.id.clone()),
        s.h.engine.approve_review(stopped.id.clone())
    );
    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1);
    s.h.until_note(&stopped.id, Note::PrOpen { number: 7 })
        .await;
    // And a later one finds a task in Done.
    let late = s.h.engine.approve_review(stopped.id.clone()).await;
    assert!(late.is_err());
    assert_eq!(count(&s.h.bins.gh_calls(), "pr create"), 1);
    let items = s.h.items(&stopped.id).await;
    assert_eq!(
        items
            .iter()
            .filter(|i| i.body == ItemBody::ApprovedAnyway)
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_is_refused_unless_review_stopped_the_task() {
    let mut s = setup(2, false).await;
    let hang = script_until_review().stage("review", "[[hang]]");
    let task = run(&mut s, hang).await;
    // While Review runs, the run is active and the state says so.
    let running =
        s.h.until_thread(&task.id, |t| {
            t.stage == Some(Stage::Review) && t.status == Status::Running
        })
        .await;
    let err =
        s.h.engine
            .approve_review(running.id.clone())
            .await
            .unwrap_err();
    assert!(err.to_string().contains("not waiting"), "{err}");
    s.h.engine.stop_thread(task.id.clone()).await.unwrap();
    let stopped = s.h.until_note(&task.id, Note::StoppedByUser).await;
    // Stopped by the user is not too many rounds.
    assert!(s.h.engine.approve_review(stopped.id.clone()).await.is_err());
    assert_eq!(count(&s.h.bins.gh_calls(), "pr create"), 0);

    // A plan waiting for its approval, a conversation, and a task that is already done.
    let plan =
        s.h.engine
            .create_task(NewTask {
                project_id: s.project.id.clone(),
                title: "Another".into(),
                description: happy_script().build(),
                stage_models: Default::default(),
                queue: true,
            })
            .await
            .unwrap();
    s.h.until_note(&plan.id, Note::PlanReady).await;
    assert!(s.h.engine.approve_review(plan.id.clone()).await.is_err());
    s.h.engine.approve_plan(plan.id.clone()).await.unwrap();
    let done = s.h.until_note(&plan.id, Note::PrOpen { number: 7 }).await;
    assert!(s.h.engine.approve_review(done.id.clone()).await.is_err());
    let chat =
        s.h.engine
            .create_thread(NewThread {
                project_id: s.project.id.clone(),
                selection: selection(&s.h.engine.snapshot().await.unwrap().accounts[0], "sonnet"),
                permission: Permission::Ask,
                text: "hello".into(),
                workspace: Workspace::Current { branch: None },
            })
            .await
            .unwrap();
    assert!(s.h.engine.approve_review(chat.id).await.is_err());
    assert!(
        s.h.engine
            .approve_review(ThreadId::generate())
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_broke_the_rules_cannot_be_approved_anyway() {
    let mut s = setup(2, false).await;
    // The reviewer edits a tracked file: the stage fails and the task never reaches the
    // state that can be approved.
    let script = script_until_review().stage(
        "review",
        &format!(
            "[[write:out.txt:tampered\n]]{}",
            json_block(&rejected_with_checks())
        ),
    );
    let task = run(&mut s, script).await;
    let failed =
        s.h.until_thread(&task.id, |t| t.status == Status::Failed)
            .await;
    assert!(s.h.engine.approve_review(failed.id.clone()).await.is_err());
    assert_eq!(count(&s.h.bins.gh_calls(), "pr create"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_with_uncommitted_changes_is_not_published_until_it_is_clean() {
    let mut s = setup(2, false).await;
    let stopped = too_many_rounds(&mut s).await;
    let worktree = stopped.worktree.clone().unwrap();
    std::fs::write(worktree.join("out.txt"), "edited by hand\n").unwrap();
    let err =
        s.h.engine
            .approve_review(stopped.id.clone())
            .await
            .unwrap_err();
    assert!(err.to_string().contains("uncommitted"), "{err}");
    assert_eq!(s.h.thread(&stopped.id).await.status, Status::NeedsYou);
    assert_eq!(count(&s.h.bins.gh_calls(), "pr create"), 0);
    common::git(&worktree, &["checkout", "--", "out.txt"]);
    // Untracked files (what a test run leaves behind) do not count.
    std::fs::write(worktree.join("build.log"), "ran tests\n").unwrap();
    s.h.engine.approve_review(stopped.id.clone()).await.unwrap();
    s.h.until_note(&stopped.id, Note::PrOpen { number: 7 })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_stopped_before_reviews_were_kept_as_data_can_still_be_approved() {
    let mut s = setup(2, false).await;
    let stopped = too_many_rounds(&mut s).await;
    // What a database written before `review` existed holds: no review in the thread.
    s.h.engine.shutdown().await;
    let db = rusqlite::Connection::open(s.h.data.path().join("apex.db")).unwrap();
    let changed = db
        .execute(
            "UPDATE threads SET running = 0, data = json_remove(data, '$.review') WHERE id = ?1",
            [&stopped.id.0],
        )
        .unwrap();
    assert_eq!(changed, 1);
    drop(db);
    s.h.reopen(|_| {}).await;
    let loaded = s.h.thread(&stopped.id).await;
    assert!(loaded.review.is_none());
    assert_eq!(loaded.note, Note::TooManyRounds { rounds: 2 });
    s.h.engine.approve_review(stopped.id.clone()).await.unwrap();
    let task =
        s.h.until_note(&stopped.id, Note::PrOpen { number: 7 })
            .await;
    assert_eq!(task.review.unwrap().verdict, ReviewVerdict::ApprovedAnyway);
    let body = s.h.bins.gh_body();
    assert!(
        body.contains("## Review not approved: open points"),
        "{body}"
    );
    assert!(body.contains("Not approved."), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_from_review_forgets_what_it_said() {
    let mut s = setup(2, false).await;
    let stopped = too_many_rounds(&mut s).await;
    assert!(stopped.review.is_some());
    s.h.engine
        .move_task(stopped.id.clone(), Stage::Backlog, None)
        .await
        .unwrap();
    assert!(s.h.thread(&stopped.id).await.review.is_none());
}
