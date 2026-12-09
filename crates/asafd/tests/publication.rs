#![cfg(unix)]
mod support;

use asaf_core::{NewTask, Store};
use asaf_protocol::{Task, TaskPriority, TaskStage, TaskStatus};
use asafd::Daemon;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

struct Env {
    _repo: tempfile::TempDir,
    data: tempfile::TempDir,
    d: Daemon,
    id: String,
    wt: PathBuf,
}

fn env() -> Env {
    let repo = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    support::git(repo.path(), &["init", "-b", "main"]);
    support::git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let github = support::publication_fixture(repo.path(), data.path());
    let s = Store::open(&data.path().join("asaf.db")).unwrap();
    let project = s.add_project(repo.path().to_str().unwrap(), None).unwrap();
    let task = s
        .create_task(NewTask {
            project_id: project.id,
            title: "Nova feature".into(),
            description: "Implementar funcionalidade".into(),
            base_branch: "main".into(),
            priority: TaskPriority::High,
            stage: TaskStage::Backlog,
        })
        .unwrap();
    let wt = data.path().join("task-wt");
    asaf_git::add_worktree(repo.path(), &wt, "asaf/task-1-feature", true, Some("main")).unwrap();
    asaf_git::ensure_info_exclude(repo.path(), ".asaf/").unwrap();
    std::fs::write(wt.join("feature.txt"), "implementado\n").unwrap();
    std::fs::create_dir_all(wt.join(".asaf/attachments")).unwrap();
    std::fs::write(wt.join(".asaf/attachments/spec.txt"), "anexo").unwrap();
    s.set_task_worktree(&task.id, "asaf/task-1-feature", wt.to_str().unwrap())
        .unwrap();
    s.add_artifact(
        &task.id,
        TaskStage::Planning,
        "plan",
        "Plano aprovado",
        None,
    )
    .unwrap();
    s.add_artifact(
        &task.id,
        TaskStage::Implementing,
        "implementation",
        "Resumo: feature implementada. Testes: cargo test passou.",
        None,
    )
    .unwrap();
    s.add_artifact(
        &task.id,
        TaskStage::Review,
        "review",
        "Review aprovado",
        None,
    )
    .unwrap();
    s.set_task_stage_status(&task.id, TaskStage::PullRequest, TaskStatus::Queued, None)
        .unwrap();
    let d = Daemon::new(s)
        .with_github(github)
        .with_pipeline_tick(Duration::from_millis(20))
        .with_spec_hook(|mut s| {
            s.program = "false".into();
            s.args.clear();
            s
        });
    Env {
        _repo: repo,
        data,
        d,
        id: task.id,
        wt,
    }
}

async fn wait(e: &Env, status: TaskStatus) -> Task {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let t = e.d.store().get_task(&e.id).unwrap();
            if t.status == status {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("task: {:?}", e.d.store().get_task(&e.id)))
}

#[tokio::test]
async fn publishes_commit_branch_and_pr_without_attachments() {
    let e = env();
    e.d.start_pipeline();
    let t = wait(&e, TaskStatus::WaitingHuman).await;
    assert_eq!(t.pr_number, Some(42));
    assert_eq!(
        t.pr_url.as_deref(),
        Some("https://github.com/test/repo/pull/42")
    );
    assert!(support::git(&e.wt, &["status", "--porcelain"]).is_empty());
    let files = support::git(&e.wt, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(files, "feature.txt");
    let remote_head = support::git(
        &e.wt,
        &["ls-remote", "origin", "refs/heads/asaf/task-1-feature"],
    );
    assert!(remote_head.starts_with(&support::git(&e.wt, &["rev-parse", "HEAD"])));
    let body = std::fs::read_to_string(e.data.path().join("pr-body")).unwrap();
    assert!(body.contains("cargo test passou"));
    assert!(body.contains("Implementar funcionalidade"));
    let status = e.d.handle("pipeline.status", json!({})).await.unwrap();
    assert_eq!(status["queued"], 0);
}

#[tokio::test]
async fn create_failure_retries_without_duplicate_commit_or_pr() {
    let e = env();
    std::fs::write(e.data.path().join("fail-create"), "").unwrap();
    e.d.start_pipeline();
    wait(&e, TaskStatus::Error).await;
    let head = support::git(&e.wt, &["rev-parse", "HEAD"]);
    std::fs::remove_file(e.data.path().join("fail-create")).unwrap();
    e.d.handle("task.retry", json!({"id":e.id})).await.unwrap();
    wait(&e, TaskStatus::WaitingHuman).await;
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), head);
    // Reiniciar a publicação com PR existente só reaproveita o vínculo.
    e.d.store()
        .set_task_stage_status(&e.id, TaskStage::PullRequest, TaskStatus::Error, None)
        .unwrap();
    e.d.handle("task.retry", json!({"id":e.id})).await.unwrap();
    wait(&e, TaskStatus::WaitingHuman).await;
    let calls = std::fs::read(e.data.path().join("gh-calls")).unwrap();
    assert_eq!(
        calls.split(|b| *b == 0).filter(|a| *a == b"create").count(),
        2
    );
}

#[tokio::test]
async fn refuses_wrong_branch_without_committing_or_pushing() {
    let e = env();
    support::git(&e.wt, &["checkout", "-b", "unexpected"]);
    let before = support::git(&e.wt, &["rev-parse", "HEAD"]);
    e.d.start_pipeline();
    wait(&e, TaskStatus::Error).await;
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), before);
    assert!(!e.data.path().join("pr.json").exists());
}

fn snapshot(e: &Env, edit: impl FnOnce(&mut serde_json::Value)) {
    let file = e.data.path().join("pr.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    edit(&mut value);
    // Renomear evita o watcher ler JSON parcial.
    let temp = file.with_extension("tmp");
    std::fs::write(&temp, value.to_string()).unwrap();
    std::fs::rename(temp, file).unwrap();
}

async fn wait_stage(e: &Env, stage: TaskStage) -> Task {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let t = e.d.store().get_task(&e.id).unwrap();
            if t.stage == stage {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("stage não alcançada: {:?}", e.d.store().get_task(&e.id)))
}

#[tokio::test]
async fn watcher_confirms_merge_and_removes_only_task_worktree_and_branch() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(&e, |p| p["state"] = json!("MERGED"));
    wait_stage(&e, TaskStage::Done).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while e.d.store().get_task(&e.id).unwrap().worktree_path.is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(!e.wt.exists());
    assert!(!asaf_git::branch_exists(
        e._repo.path(),
        "asaf/task-1-feature"
    ));
    assert!(e._repo.path().exists());
    assert_eq!(e.d.store().list_artifacts(&e.id).unwrap().len(), 4);
}

#[tokio::test]
async fn watcher_preserves_dirty_worktree_after_merge() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    std::fs::write(e.wt.join("local-note.txt"), "não remover").unwrap();
    snapshot(&e, |p| p["state"] = json!("MERGED"));
    wait_stage(&e, TaskStage::Done).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        std::fs::read_to_string(e.wt.join("local-note.txt")).unwrap(),
        "não remover"
    );
    assert!(e
        .d
        .store()
        .task_events(&e.id)
        .unwrap()
        .iter()
        .any(|x| x.kind == "cleanup_skipped"));
}

#[tokio::test]
async fn watcher_returns_failed_checks_to_implementation_with_feedback_once_per_head() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(
        &e,
        |p| {
            p["statusCheckRollup"] =
                json!([{"name":"CI","status":"COMPLETED","conclusion":"FAILURE"}])
        },
    );
    wait_stage(&e, TaskStage::Implementing).await;
    wait(&e, TaskStatus::Error).await;
    let feedback =
        e.d.store()
            .latest_artifact(&e.id, "pr_feedback")
            .unwrap()
            .unwrap();
    assert!(feedback.content.contains("CI"));
    let threads = e.d.store().list_task_threads(&e.id).unwrap();
    let prompt = e.d.store().messages(&threads[0].id).unwrap();
    assert!(prompt.iter().any(|m| m.content.contains("CI")));
    e.d.store()
        .set_task_stage_status(
            &e.id,
            TaskStage::PullRequest,
            TaskStatus::WaitingHuman,
            None,
        )
        .unwrap();
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert_eq!(
        e.d.store().get_task(&e.id).unwrap().stage,
        TaskStage::PullRequest
    );
    assert_eq!(
        e.d.store()
            .latest_artifact(&e.id, "pr_feedback")
            .unwrap()
            .unwrap()
            .version,
        1
    );
}

#[tokio::test]
async fn watcher_blocks_closed_pr_and_returns_review_findings_for_correction() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(&e, |p| {
        p["reviewDecision"] = json!("CHANGES_REQUESTED");
        p["reviews"] = json!([{"id":"R1","author":{"login":"reviewer"},"state":"CHANGES_REQUESTED","body":"Adicionar validação de entrada"}]);
    });
    wait_stage(&e, TaskStage::Implementing).await;
    assert!(e
        .d
        .store()
        .latest_artifact(&e.id, "pr_feedback")
        .unwrap()
        .unwrap()
        .content
        .contains("Adicionar validação"));
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(&e, |p| p["state"] = json!("CLOSED"));
    let t = wait(&e, TaskStatus::Blocked).await;
    assert_eq!(t.stage, TaskStage::PullRequest);
    assert!(e.wt.exists());
}

#[tokio::test]
async fn push_failure_preserves_commit_and_retry_never_forces_remote() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    let hook = e.data.path().join("remote.git/hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\necho 'push recusado' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.d.start_pipeline();
    let failed = wait(&e, TaskStatus::Error).await;
    assert!(failed.error.unwrap().contains("push"));
    assert!(!e.data.path().join("pr.json").exists());
    let head = support::git(&e.wt, &["rev-parse", "HEAD"]);
    std::fs::remove_file(hook).unwrap();
    e.d.handle("task.retry", json!({"id":e.id})).await.unwrap();
    wait(&e, TaskStatus::WaitingHuman).await;
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        support::git(&e.wt, &["rev-list", "--count", "main..HEAD"]),
        "1"
    );
}

#[tokio::test]
async fn restart_recovers_remote_pr_created_before_database_checkpoint() {
    let e = env();
    let (head, _) = asaf_git::publication::commit_changes(&e.wt, "feat: checkpoint").unwrap();
    asaf_git::publication::push(&e.wt, "asaf/task-1-feature").unwrap();
    let gh = asaf_git::github::Github::new(e.data.path().join("gh-fixture"));
    gh.create(&e.wt, "asaf/task-1-feature", "main", "Feature", "body")
        .unwrap();
    e.d.store()
        .set_task_stage_status(&e.id, TaskStage::PullRequest, TaskStatus::Running, None)
        .unwrap();
    let resumed = Daemon::open(&e.data.path().join("asaf.db"))
        .unwrap()
        .with_github(gh)
        .with_pipeline_tick(Duration::from_millis(20));
    assert_eq!(
        resumed.store().get_task(&e.id).unwrap().status,
        TaskStatus::Queued
    );
    resumed.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), head);
    let calls = std::fs::read(e.data.path().join("gh-calls")).unwrap();
    assert_eq!(
        calls.split(|b| *b == 0).filter(|a| *a == b"create").count(),
        1
    );
}

#[tokio::test]
async fn no_changes_errors_without_empty_commit_or_pr() {
    let e = env();
    std::fs::remove_file(e.wt.join("feature.txt")).unwrap();
    let before = support::git(&e.wt, &["rev-parse", "HEAD"]);
    e.d.start_pipeline();
    let t = wait(&e, TaskStatus::Error).await;
    assert!(t.error.unwrap().contains("Não há alterações"));
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), before);
    assert!(!e.data.path().join("pr.json").exists());
}

#[tokio::test]
async fn cancel_before_commit_prevents_publication_and_preserves_changes() {
    let e = env();
    let program = e.data.path().join("gh-fixture");
    let script = std::fs::read_to_string(&program)
        .unwrap()
        .replace("'pr list')", "'pr list') sleep 0.3;");
    std::fs::write(&program, script).unwrap();
    let before = support::git(&e.wt, &["rev-parse", "HEAD"]);
    e.d.start_pipeline();
    wait(&e, TaskStatus::Running).await;
    e.d.handle("task.cancel", json!({"id":e.id})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(
        e.d.store().get_task(&e.id).unwrap().stage,
        TaskStage::Canceled
    );
    assert_eq!(support::git(&e.wt, &["rev-parse", "HEAD"]), before);
    assert!(!e.data.path().join("pr.json").exists());
    assert!(e.wt.join("feature.txt").exists());
}

#[tokio::test]
async fn merge_cleanup_preserves_local_commits_not_in_pr() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    support::git(&e.wt, &["commit", "--allow-empty", "-m", "local commit"]);
    snapshot(&e, |p| p["state"] = json!("MERGED"));
    wait_stage(&e, TaskStage::Done).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(e.wt.exists());
    assert!(asaf_git::branch_exists(
        e._repo.path(),
        "asaf/task-1-feature"
    ));
}

#[tokio::test]
async fn conflicts_trigger_feedback_but_pending_checks_keep_waiting() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(&e, |p| {
        p["statusCheckRollup"] = json!([{"name":"CI","status":"IN_PROGRESS","conclusion":""}])
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        e.d.store().get_task(&e.id).unwrap().status,
        TaskStatus::WaitingHuman
    );
    assert!(e
        .d
        .store()
        .latest_artifact(&e.id, "pr_feedback")
        .unwrap()
        .is_none());
    snapshot(&e, |p| p["mergeable"] = json!("CONFLICTING"));
    wait_stage(&e, TaskStage::Implementing).await;
    assert!(e
        .d
        .store()
        .latest_artifact(&e.id, "pr_feedback")
        .unwrap()
        .unwrap()
        .content
        .contains("Conflitos"));
}

#[tokio::test]
async fn human_review_is_not_reapplied_to_every_new_head_before_rereview() {
    let e = env();
    e.d.start_pipeline();
    wait(&e, TaskStatus::WaitingHuman).await;
    snapshot(&e, |p| {
        p["reviewDecision"] = json!("CHANGES_REQUESTED");
        p["reviews"] = json!([{"id":"R1","author":{"login":"reviewer"},"state":"CHANGES_REQUESTED","body":"Corrigir entrada"}]);
    });
    wait_stage(&e, TaskStage::Implementing).await;
    wait(&e, TaskStatus::Error).await;
    // Simula correção já publicada; o review humano antigo ainda está pendente no GitHub.
    e.d.store()
        .set_task_stage_status(
            &e.id,
            TaskStage::PullRequest,
            TaskStatus::WaitingHuman,
            None,
        )
        .unwrap();
    snapshot(&e, |p| p["headRefOid"] = json!("new-head-after-fix"));
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert_eq!(
        e.d.store().get_task(&e.id).unwrap().stage,
        TaskStage::PullRequest
    );
    assert_eq!(
        e.d.store()
            .latest_artifact(&e.id, "pr_feedback")
            .unwrap()
            .unwrap()
            .version,
        1
    );
}
