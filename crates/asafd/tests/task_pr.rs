use asaf_core::Store;
use asaf_protocol::RpcError;
use asafd::Daemon;
use serde_json::json;

#[tokio::test]
async fn pr_actions_reject_unknown_tasks_before_calling_github() {
    let d = Daemon::new(Store::in_memory().unwrap());
    for method in ["task.pr", "task.pr_review"] {
        let error = d
            .handle(
                method,
                json!({"id":"missing", "event":"approve", "body":""}),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, RpcError::INVALID_PARAMS);
    }
}

#[cfg(unix)]
mod github_cli {
    use super::*;
    use asaf_core::NewTask;
    use asaf_protocol::{Task, TaskPriority, TaskStage, TaskStatus};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn env(head: &str) -> (tempfile::TempDir, Daemon, Task, PathBuf) {
        let data = tempfile::tempdir().unwrap();
        let log = data.path().join("calls");
        let program = data.path().join("gh-fixture");
        let raw = json!({"number":42,"title":"Implementar login","state":"OPEN","author":{"login":"dev"},
        "headRefName":head,"baseRefName":"main","url":"https://github.com/acme/app/pull/42", "isDraft":false,
        "body":"## Objetivo\nLogin seguro", "mergeable":"MERGEABLE", "reviewDecision":"REVIEW_REQUIRED",
        "statusCheckRollup":[
            {"name":"CI","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://github.com/acme/app/actions/runs/1"},
            {"context":"lint","state":"PENDING","targetUrl":"https://example.test/check"}
        ]});
        let quote =
            |p: &std::path::Path| format!("'{}'", p.display().to_string().replace('\'', "'\"'\"'"));
        let script = format!(
            r#"#!/bin/sh
printf '%s\000' "$@" >> {log}
if [ -f {fail} ]; then echo 'falha simulada do GitHub' >&2; exit 1; fi
case "$1 $2" in
  'pr view') cat <<'ASAF_JSON'
{raw}
ASAF_JSON
  ;;
  'pr diff') printf 'diff --git a/login.ts b/login.ts\n+const login = true;\n';;
  'pr review') [ "$3" = '42' ] || exit 9;;
  *) exit 7;;
esac
"#,
            log = quote(&log),
            fail = quote(&log.with_extension("fail")),
            raw = raw
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = Store::in_memory().unwrap();
        let p = s.add_project(data.path().to_str().unwrap(), None).unwrap();
        let t = s
            .create_task(NewTask {
                project_id: p.id,
                title: "Login".into(),
                description: String::new(),
                base_branch: "main".into(),
                priority: TaskPriority::Medium,
                stage: TaskStage::Backlog,
            })
            .unwrap();
        s.set_task_worktree(&t.id, "asaf/task-5", data.path().to_str().unwrap())
            .unwrap();
        let t = s
            .set_task_stage_status(&t.id, TaskStage::PullRequest, TaskStatus::Queued, None)
            .unwrap();
        let d = Daemon::new(s).with_github(asaf_git::github::Github::new(program));
        (data, d, t, log)
    }

    fn args(log: &std::path::Path) -> Vec<String> {
        std::fs::read(log)
            .unwrap()
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8(a.to_vec()).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn discovers_pr_by_task_branch_and_persists_link_without_sending_a_review() {
        let (_data, d, t, log) = env("asaf/task-5");
        let pr = d.handle("task.pr", json!({"id":t.id})).await.unwrap();
        assert_eq!(pr["number"], 42);
        assert_eq!(pr["checks"][0]["conclusion"], "SUCCESS");
        assert_eq!(pr["checks"][1]["name"], "lint");
        assert_eq!(pr["checks"][1]["conclusion"], "PENDING");
        assert!(pr["diff"].as_str().unwrap().contains("+const login"));
        let updated = d.store().get_task(&t.id).unwrap();
        assert_eq!(updated.pr_number, Some(42));
        assert_eq!(
            updated.pr_url.as_deref(),
            Some("https://github.com/acme/app/pull/42")
        );
        // Consultar um PR não pode pular a publicação de alterações ainda na fila.
        assert_eq!(updated.status, TaskStatus::Queued);
        assert_eq!(updated.pr_summary.as_ref().unwrap().checks.len(), 2);
        let called = args(&log);
        assert_eq!(&called[..3], ["pr", "view", "asaf/task-5"]);
        assert!(!called.iter().any(|a| a == "review"));
        d.handle("task.pr", json!({"id":t.id})).await.unwrap();
        assert_eq!(
            d.store()
                .task_events(&t.id)
                .unwrap()
                .iter()
                .filter(|e| e.kind == "pr_linked")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn reviews_use_the_linked_pr_and_require_feedback_for_changes() {
        let (_data, d, t, log) = env("asaf/task-5");
        d.handle("task.pr", json!({"id":t.id})).await.unwrap();
        let err = d
            .handle(
                "task.pr_review",
                json!({"id":t.id,"event":"request_changes","body":"  "}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, RpcError::INVALID_PARAMS);
        assert!(!args(&log).iter().any(|a| a == "review"));
        let body = "Revise entrada vazia; $(não executar)";
        d.handle(
            "task.pr_review",
            json!({"id":t.id,"event":"request_changes","body":body}),
        )
        .await
        .unwrap();
        d.handle(
            "task.pr_review",
            json!({"id":t.id,"event":"approve","body":""}),
        )
        .await
        .unwrap();
        let called = args(&log);
        assert!(called
            .windows(6)
            .any(|a| a == ["pr", "review", "42", "--request-changes", "--body", body]));
        assert!(called
            .windows(5)
            .any(|a| a == ["pr", "review", "42", "--approve", "--body"]));
        assert_eq!(
            d.store()
                .task_events(&t.id)
                .unwrap()
                .iter()
                .filter(|e| e.kind == "pr_review_sent")
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn wrong_branch_and_failed_reviews_do_not_record_success() {
        let (_data, d, t, _log) = env("other-branch");
        assert!(d.handle("task.pr", json!({"id":t.id})).await.is_err());
        assert_eq!(d.store().get_task(&t.id).unwrap().pr_number, None);
        let (_data, d, t, log) = env("asaf/task-5");
        d.handle("task.pr", json!({"id":t.id})).await.unwrap();
        std::fs::write(log.with_extension("fail"), "").unwrap();
        assert!(d
            .handle("task.pr_review", json!({"id":t.id,"event":"approve"}))
            .await
            .is_err());
        assert!(d
            .store()
            .task_events(&t.id)
            .unwrap()
            .iter()
            .all(|e| e.kind != "pr_review_sent"));
    }
}
