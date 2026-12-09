use asaf_core::Store;
use asaf_protocol::{methods as m, RpcError};
use asafd::Daemon;
use serde_json::{json, Value};
use std::time::Duration;
mod support;

async fn call(d: &Daemon, method: &str, params: Value) -> Value {
    d.handle(method, params).await.unwrap()
}

fn repo() -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    support::git(r.path(), &["init", "-b", "main"]);
    support::git(
        r.path(),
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
    r
}

#[tokio::test]
async fn project_overrides_persist_and_preview_explains_field_sources() {
    let r = repo();
    let d = Daemon::new(Store::in_memory().unwrap());
    let project = call(
        &d,
        m::PROJECT_ADD,
        json!({"path":r.path(),"icon":"rocket","color":"#ffffff","default_agent":"claude"}),
    )
    .await;
    let updated=call(&d,"project.update_meta",json!({"id":project["id"],"pipeline_config":{"implementing":{"agent":"codex","model":"project-model"}}})).await;
    assert_eq!(updated["icon"], "rocket");
    assert_eq!(updated["color"], "#ffffff");
    assert_eq!(updated["default_agent"], "claude");
    let effective=call(&d,"pipeline.resolve",json!({"project_id":project["id"],"task_config":{"implementing":{"model":"task-model"},"review":{"permission_mode":"auto"}}})).await;
    let implementation = effective
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "implementing")
        .unwrap();
    assert_eq!(implementation["agent"], "codex");
    assert_eq!(implementation["options"]["model"], "task-model");
    assert_eq!(implementation["sources"]["agent"], "project");
    assert_eq!(implementation["sources"]["model"], "task");
    let review = effective
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "review")
        .unwrap();
    assert_eq!(review["options"]["permission_mode"], "plan");
    assert_eq!(review["sources"]["permission_mode"], "enforced");
    let preview = call(
        &d,
        "pipeline.resolve",
        json!({"project_id":project["id"],"project_config":{"implementing":{"agent":"gemini"}}}),
    )
    .await;
    let preview = preview
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "implementing")
        .unwrap();
    assert_eq!(preview["agent"], "gemini");
    assert_eq!(preview["sources"]["agent"], "project");
    let persisted = call(&d, m::PROJECT_LIST, json!({})).await;
    assert_eq!(
        persisted[0]["pipeline_config"]["implementing"]["agent"],
        "codex"
    );
    let bad = d
        .handle(
            "project.update_meta",
            json!({"id":project["id"],"pipeline_config":{"invalid_stage":{}}}),
        )
        .await
        .unwrap_err();
    assert_eq!(bad.code, RpcError::INVALID_PARAMS);
    let cleared = call(
        &d,
        "project.update_meta",
        json!({"id":project["id"],"pipeline_config":null}),
    )
    .await;
    assert!(cleared["pipeline_config"].is_null());
}

#[tokio::test]
async fn task_creation_saves_overrides_before_queueing() {
    let r = repo();
    let d = Daemon::new(Store::in_memory().unwrap());
    let p = call(&d, m::PROJECT_ADD, json!({"path":r.path()})).await;
    let t=call(&d,m::TASK_CREATE,json!({"project_id":p["id"],"title":"Configured","stage":"todo","agent_config":{"research":{"agent":"codex","model":"selected-model"}}})).await;
    assert_eq!(t["agent_config"]["research"]["agent"], "codex");
    assert_eq!(t["status"], "queued");
    let listed = call(&d, m::TASK_LIST, json!({})).await;
    assert_eq!(listed[0]["agent_config"], t["agent_config"]);
}

#[tokio::test]
async fn reordering_broadcasts_positions_of_all_affected_tasks() {
    let r = repo();
    let d = Daemon::new(Store::in_memory().unwrap());
    let p = call(&d, m::PROJECT_ADD, json!({"path":r.path()})).await;
    let a = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"A"}),
    )
    .await;
    let b = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"B"}),
    )
    .await;
    let c = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"C"}),
    )
    .await;
    let mut notes = d.subscribe();
    call(
        &d,
        m::TASK_MOVE,
        json!({"id":c["id"],"stage":"backlog","before_id":a["id"]}),
    )
    .await;
    let mut positions = std::collections::HashMap::new();
    while let Ok(raw) = notes.try_recv() {
        let n: Value = serde_json::from_str(&raw).unwrap();
        if n["method"] == m::EV_TASK_UPDATED {
            positions.insert(
                n["params"]["task"]["id"].as_str().unwrap().to_string(),
                n["params"]["task"]["queue_pos"].as_i64().unwrap(),
            );
        }
    }
    assert_eq!(positions.get(a["id"].as_str().unwrap()), Some(&1));
    assert_eq!(positions.get(b["id"].as_str().unwrap()), Some(&2));
    assert_eq!(positions.get(c["id"].as_str().unwrap()), Some(&0));
}

#[tokio::test]
async fn task_usage_is_isolated_from_other_tasks_and_unknown_cost_is_not_zero() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let d = Daemon::new(Store::in_memory().unwrap())
        .with_github(support::publication_fixture(r.path(), data.path()))
        .with_spec_hook(|mut s| {
            s.program = "cat".into();
            s.args = vec![format!(
                "{}/../asaf-agents/tests/fixtures/claude.jsonl",
                env!("CARGO_MANIFEST_DIR")
            )];
            s
        })
        .with_pipeline_tick(Duration::from_millis(20));
    let p = call(&d, m::PROJECT_ADD, json!({"path":r.path()})).await;
    let mut settings = d.store().settings().unwrap();
    settings.worktree_root = data.path().join("wt").to_str().unwrap().into();
    d.store().save_settings(&settings).unwrap();
    let backlog = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"Sem execuções"}),
    )
    .await;
    assert!(backlog["usage"]["cost_usd"].is_null());
    assert_eq!(backlog["usage"]["reports"], 0);
    d.start_pipeline();
    let a = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"A","stage":"todo"}),
    )
    .await;
    let b = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id":p["id"],"title":"B","stage":"todo"}),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let tasks = call(&d, m::TASK_LIST, json!({})).await;
            if tasks
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| t["stage"] == "awaiting_approval")
                .count()
                == 2
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    for id in [a["id"].clone(), b["id"].clone()] {
        let detail = call(&d, m::TASK_GET, json!({"id":id})).await;
        assert_eq!(detail["task"]["usage"]["input_tokens"], 200);
        assert_eq!(detail["task"]["usage"]["output_tokens"], 40);
        assert_eq!(detail["task"]["usage"]["cost_usd"], 0.024);
        assert_eq!(detail["usage_by_stage"].as_array().unwrap().len(), 2);
    }
}
