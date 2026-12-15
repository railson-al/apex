use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use apex_core::Store;
use apex_protocol::{
    methods as m, AgentKind, Effort, Message, PipelineSettings, PipelineStage, Project, Role,
    RpcError, RunOptions, Settings, Task, TaskAttachment, TaskEvent, TaskPriority, TaskStage,
    TaskStatus, Thread, ThreadState, Worktree,
};
use apexd::{Daemon, TurnOutcome};
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success());
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(
        d.path(),
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    std::fs::write(d.path().join("README.md"), "oi").unwrap();
    d
}

fn fixture_daemon() -> Daemon {
    let fx = format!(
        "{}/../apex-agents/tests/fixtures/claude.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    Daemon::new(Store::in_memory().unwrap()).with_spec_hook(move |mut s| {
        s.program = "cat".into();
        s.args = vec![fx.clone()];
        s
    })
}

async fn call<T: serde::de::DeserializeOwned>(d: &Daemon, method: &str, params: Value) -> T {
    serde_json::from_value(
        d.handle(method, params)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e:?}")),
    )
    .unwrap()
}

#[tokio::test]
async fn full_flow_project_worktree_thread() {
    let r = repo();
    let d = fixture_daemon();
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;

    let wts: Vec<Worktree> = call(
        &d,
        m::WORKTREE_ADD,
        json!({"project_id": proj.id, "branch": "feat/a"}),
    )
    .await;
    assert_eq!(wts.len(), 2);
    let wt = wts.iter().find(|w| !w.is_main).unwrap().path.clone();

    let th: Thread = call(
        &d,
        m::THREAD_CREATE,
        json!({"project_id": proj.id, "worktree_path": wt}),
    )
    .await;
    let mut notes = d.subscribe();
    let _: Message = call(
        &d,
        m::THREAD_SEND,
        json!({"id": th.id, "text": "liste os arquivos"}),
    )
    .await;

    // aguarda o estado voltar para idle
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let n: Value = serde_json::from_str(&notes.recv().await.unwrap()).unwrap();
            if n["method"] == m::EV_THREAD_STATE && n["params"]["state"] == "idle" {
                break;
            }
        }
    })
    .await
    .expect("turno não terminou");

    let msgs: Vec<Message> = call(&d, m::THREAD_MESSAGES, json!({"id": th.id})).await;
    let roles: Vec<Role> = msgs.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::Tool, Role::Assistant]
    );
    assert_eq!(msgs.last().unwrap().content, "Pronto.");

    let t2: Vec<Thread> = call(&d, m::THREAD_LIST, json!({"project_id": proj.id})).await;
    assert_eq!(t2[0].agent_session_id.as_deref(), Some("c-1"));
    assert_eq!(t2[0].title, "liste os arquivos");

    let status: Vec<Value> = call(&d, m::AGENT_STATUS, json!(null)).await;
    let claude = status.iter().find(|s| s["agent"] == "claude").unwrap();
    assert_eq!(claude["usage"]["input_tokens"], 100);

    // remover worktree principal é proibido; secundária ok
    assert!(d
        .handle(
            m::WORKTREE_REMOVE,
            json!({"project_id": proj.id, "path": wts[0].path})
        )
        .await
        .is_err());
    let left: Vec<Worktree> = call(
        &d,
        m::WORKTREE_REMOVE,
        json!({"project_id": proj.id, "path": wt, "force": true}),
    )
    .await;
    assert_eq!(left.len(), 1);
}

#[tokio::test]
async fn removing_dirty_worktree_returns_structured_error_until_forced() {
    let r = repo();
    let d = fixture_daemon();
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let wts: Vec<Worktree> = call(
        &d,
        m::WORKTREE_ADD,
        json!({"project_id": proj.id, "branch": "feat/dirty"}),
    )
    .await;
    let wt = wts.iter().find(|w| !w.is_main).unwrap().path.clone();
    std::fs::write(Path::new(&wt).join("novo.txt"), "x").unwrap();

    let err = d
        .handle(
            m::WORKTREE_REMOVE,
            json!({"project_id": proj.id, "path": wt}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, RpcError::WORKTREE_DIRTY);
    assert!(Path::new(&wt).exists(), "nada pode ser apagado sem force");

    let left: Vec<Worktree> = call(
        &d,
        m::WORKTREE_REMOVE,
        json!({"project_id": proj.id, "path": wt, "force": true}),
    )
    .await;
    assert_eq!(left.len(), 1);
    assert!(!Path::new(&wt).exists());
}

#[tokio::test]
async fn fs_and_git_are_restricted_to_known_projects() {
    let r = repo();
    let d = fixture_daemon();
    assert!(
        d.handle(m::FS_TREE, json!({"root": r.path()}))
            .await
            .is_err(),
        "projeto não registrado"
    );
    let _: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let tree: Vec<Value> = call(&d, m::FS_TREE, json!({"root": r.path()})).await;
    assert_eq!(tree[0]["name"], "README.md");
    let content: String = call(
        &d,
        m::FS_READ,
        json!({"root": r.path(), "path": "README.md"}),
    )
    .await;
    assert_eq!(content, "oi");
    assert!(d
        .handle(m::FS_READ, json!({"root": r.path(), "path": "../x"}))
        .await
        .is_err());
    assert!(d.handle(m::FS_TREE, json!({"root": "/etc"})).await.is_err());
    let st: Value = call(&d, m::GIT_STATUS, json!({"root": r.path()})).await;
    assert_eq!(st["branch"], "main");

    git(r.path(), &["config", "user.email", "t@t"]);
    git(r.path(), &["config", "user.name", "t"]);
    std::fs::remove_file(r.path().join("README.md")).unwrap();
    std::fs::write(r.path().join("novo.txt"), "x").unwrap();
    for method in [m::GIT_STAGE, m::GIT_DISCARD, m::GIT_PUSH] {
        assert!(d
            .handle(method, json!({"root": "/etc", "paths": ["hosts"]}))
            .await
            .is_err());
    }
    let st: Value = call(
        &d,
        m::GIT_STAGE,
        json!({"root": r.path(), "paths": ["novo.txt"]}),
    )
    .await;
    assert_eq!(st["changes"][0]["code"], "A ");
    let st: Value = call(
        &d,
        m::GIT_COMMIT,
        json!({"root": r.path(), "message": "novo"}),
    )
    .await;
    assert_eq!(st["changes"], json!([]));
}

#[tokio::test]
async fn rejects_non_git_project_and_unknown_method() {
    let d = fixture_daemon();
    let dir = tempfile::tempdir().unwrap();
    assert!(d
        .handle(m::PROJECT_ADD, json!({"path": dir.path()}))
        .await
        .is_err());
    let e = d.handle("nope", json!(null)).await.unwrap_err();
    assert_eq!(e.code, apex_protocol::RpcError::METHOD_NOT_FOUND);
}

#[cfg(unix)]
#[tokio::test]
async fn socket_roundtrip() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("s/apexd.sock");
    let sock_s = sock.to_string_lossy().to_string();
    let d = fixture_daemon();
    tokio::spawn(async move { apexd::serve(d, &sock_s).await.unwrap() });
    let mut stream = None;
    for _ in 0..50 {
        if let Ok(s) = tokio::net::UnixStream::connect(&sock).await {
            stream = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (rd, mut wr) = stream.expect("conectar").into_split();
    wr.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"app.ping\"}\nlixo\n{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":}\n")
        .await
        .unwrap();
    let mut lines = BufReader::new(rd).lines();
    let mut got = vec![];
    for _ in 0..3 {
        got.push(
            serde_json::from_str::<Value>(&lines.next_line().await.unwrap().unwrap()).unwrap(),
        );
    }
    assert!(got
        .iter()
        .any(|v| v["id"] == 9 && v["result"]["pong"] == true));
    assert!(got.iter().any(|v| v["error"]["code"] == -32700));
    assert!(
        got.iter()
            .any(|v| v["id"] == 5 && v["error"]["code"] == -32700),
        "JSON inválido com id recuperável"
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[tokio::test]
async fn concurrent_sends_start_only_one_turn() {
    let r = repo();
    let d = Daemon::new(Store::in_memory().unwrap()).with_spec_hook(|mut s| {
        s.program = "sleep".into();
        s.args = vec!["2".into()];
        s
    });
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let th: Thread = call(
        &d,
        m::THREAD_CREATE,
        json!({"project_id": proj.id, "worktree_path": proj.path}),
    )
    .await;
    let (a, b) = tokio::join!(
        d.handle(m::THREAD_SEND, json!({"id": th.id, "text": "1"})),
        d.handle(m::THREAD_SEND, json!({"id": th.id, "text": "2"})),
    );
    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|x| **x).count(), 1);
    let c: Value = call(&d, m::THREAD_CANCEL, json!({"id": th.id})).await;
    assert_eq!(c["cancelled"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn oversized_line_is_rejected_and_connection_closed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(apexd::handle_conn(fixture_daemon(), server));
    let (mut rd, mut wr) = tokio::io::split(client);
    let writer = tokio::spawn(async move {
        wr.write_all(br#"{"jsonrpc":"2.0","id":77,"method":"fs.write","params":{"content":""#)
            .await
            .unwrap();
        let chunk = vec![b'a'; 1024 * 1024];
        for _ in 0..(apexd::MAX_LINE_BYTES / chunk.len() + 2) {
            if wr.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), rd.read_to_end(&mut out))
        .await
        .expect("conexão não fechou")
        .unwrap();
    let first: Value = serde_json::from_slice(out.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert!(first["error"]["message"]
        .as_str()
        .unwrap()
        .contains("excede"));
    assert_eq!(first["id"], 77, "erro deve carregar o id da requisição");
    assert_eq!(
        first["error"]["code"],
        apex_protocol::RpcError::INVALID_REQUEST
    );
    writer.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn responses_survive_client_half_close() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(apexd::handle_conn(fixture_daemon(), server));
    let (mut rd, mut wr) = tokio::io::split(client);
    let mut reqs = String::new();
    for i in 1..=50 {
        reqs.push_str(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{i},\"method\":\"app.ping\"}}\n"
        ));
    }
    wr.write_all(reqs.as_bytes()).await.unwrap();
    wr.shutdown().await.unwrap();
    let mut out = String::new();
    tokio::time::timeout(Duration::from_secs(10), rd.read_to_string(&mut out))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        out.lines().filter(|l| l.contains("pong")).count(),
        50,
        "mais pedidos que o limite em voo ainda são todos respondidos"
    );
}

#[tokio::test]
async fn agent_models_falls_back_with_error_instead_of_failing() {
    let d = fixture_daemon();
    // Claude não tem comando de listagem: resposta vazia com motivo, nunca erro RPC.
    let r: apex_protocol::AgentModels = call(&d, m::AGENT_MODELS, json!({"agent": "claude"})).await;
    assert_eq!(r.agent, apex_protocol::AgentKind::Claude);
    assert!(r.models.is_empty());
    assert!(r.error.is_some());
    assert!(d.handle(m::AGENT_MODELS, json!({})).await.is_err());
}

#[tokio::test]
async fn terminal_roda_shell_na_worktree_e_encerra() {
    let r = repo();
    let d = fixture_daemon();
    let _: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let mut notes = d.subscribe();
    let open: Value = call(
        &d,
        m::TERM_OPEN,
        json!({"root": r.path(), "cols": 80, "rows": 24}),
    )
    .await;
    let id = open["id"].as_str().unwrap().to_string();
    let _: Value = call(
        &d,
        m::TERM_WRITE,
        json!({"id": id, "data": "echo apex-$((40+2)); pwd\n"}),
    )
    .await;

    let mut out = String::new();
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let n: Value = serde_json::from_str(&notes.recv().await.unwrap()).unwrap();
            if n["method"] == m::EV_TERM_OUTPUT && n["params"]["id"] == id.as_str() {
                out.push_str(n["params"]["data"].as_str().unwrap());
                if out.contains("apex-42") {
                    break;
                }
            }
        }
    })
    .await;
    assert!(got.is_ok(), "sem saída esperada: {out:?}");

    let _: Value = call(&d, m::TERM_CLOSE, json!({"id": id})).await;
    let exited = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let n: Value = serde_json::from_str(&notes.recv().await.unwrap()).unwrap();
            if n["method"] == m::EV_TERM_EXIT && n["params"]["id"] == id.as_str() {
                break;
            }
        }
    })
    .await;
    assert!(exited.is_ok(), "terminal não encerrou");
    // depois de encerrado, escrever falha
    assert!(d
        .handle(m::TERM_WRITE, json!({"id": id, "data": "x"}))
        .await
        .is_err());
}

#[tokio::test]
async fn terminal_recusa_diretorio_fora_de_projeto() {
    let d = fixture_daemon();
    let tmp = tempfile::tempdir().unwrap();
    assert!(d
        .handle(m::TERM_OPEN, json!({"root": tmp.path()}))
        .await
        .is_err());
}

// ---------- tasks (Fase 1) ----------

/// Daemon com anexos num diretório temporário (nunca toca o data dir do usuário).
fn tasks_daemon(data: &Path) -> Daemon {
    Daemon::new(Store::in_memory().unwrap()).with_attachments_dir(data.join("attachments"))
}

async fn call_err(d: &Daemon, method: &str, params: Value) -> RpcError {
    d.handle(method, params).await.expect_err(method)
}

/// Espera a próxima notificação `method` (ignora as demais) e devolve os `params`.
async fn wait_note(rx: &mut tokio::sync::broadcast::Receiver<String>, method: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let v: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            if v["method"] == method {
                return v["params"].clone();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("notificação {method} não chegou"))
}

async fn create_task(d: &Daemon, project_id: &str, title: &str) -> Task {
    call(
        d,
        m::TASK_CREATE,
        json!({"project_id": project_id, "title": title}),
    )
    .await
}

async fn lane_titles(d: &Daemon, project_id: &str, stage: TaskStage) -> Vec<String> {
    let all: Vec<Task> = call(d, m::TASK_LIST, json!({"project_id": project_id})).await;
    all.into_iter()
        .filter(|t| t.stage == stage)
        .map(|t| t.title)
        .collect()
}

#[tokio::test]
async fn task_create_defaults_numbering_and_validation() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;

    let t1 = create_task(&d, &proj.id, "  Primeira  ").await;
    assert_eq!(t1.number, 1);
    assert_eq!(t1.title, "Primeira", "título sem espaços nas bordas");
    assert_eq!(t1.stage, TaskStage::Backlog);
    assert_eq!(t1.status, TaskStatus::Idle);
    assert_eq!(t1.priority, TaskPriority::Medium);
    assert_eq!(t1.base_branch, "main", "padrão = branch atual do projeto");
    assert_eq!(t1.description, "");
    assert_eq!(t1.queue_pos, 0);
    assert!(t1.attachments.is_empty());

    let t2: Task = call(
        &d,
        m::TASK_CREATE,
        json!({"project_id": proj.id, "title": "Segunda", "stage": "todo", "priority": "high"}),
    )
    .await;
    assert_eq!(t2.number, 2);
    assert_eq!(t2.stage, TaskStage::Todo);
    assert_eq!(t2.status, TaskStatus::Queued, "todo nasce queued");
    assert_eq!(t2.priority, TaskPriority::High);
    assert_eq!(t2.queue_pos, 0, "queue_pos é por raia");

    let t3 = create_task(&d, &proj.id, "Terceira").await;
    assert_eq!((t3.number, t3.queue_pos), (3, 1));

    // base padrão acompanha a branch atual do repositório
    checkout_new_branch(r.path(), "feat/a");
    let t4 = create_task(&d, &proj.id, "Na feature").await;
    assert_eq!(t4.base_branch, "feat/a");

    for bad in [
        json!({"project_id": proj.id, "title": "   "}),
        json!({"project_id": proj.id, "title": "x", "stage": "research"}),
        json!({"project_id": proj.id, "title": "x", "stage": "nope"}),
        json!({"project_id": "nao-existe", "title": "x"}),
        json!({"project_id": proj.id, "title": "x", "base_branch": "-rm"}),
    ] {
        let e = call_err(&d, m::TASK_CREATE, bad.clone()).await;
        assert_eq!(e.code, RpcError::INVALID_PARAMS, "{bad}");
    }

    let got: Value = call(&d, m::TASK_GET, json!({"id": t1.id})).await;
    assert_eq!(got["task"]["id"], json!(t1.id));
    let events: Vec<TaskEvent> = serde_json::from_value(got["events"].clone()).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, "created");

    let all: Vec<Task> = call(&d, m::TASK_LIST, json!({})).await;
    assert_eq!(all.len(), 4);
    let none: Vec<Task> = call(&d, m::TASK_LIST, json!({"project_id": "x"})).await;
    assert!(none.is_empty());
}

/// Cria e troca para uma branch nova no repositório de teste.
fn checkout_new_branch(dir: &Path, branch: &str) {
    git(dir, &["checkout", "-q", "-b", branch]);
}

#[tokio::test]
async fn task_move_reorders_lane_with_before_id() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let a = create_task(&d, &proj.id, "A").await;
    let b = create_task(&d, &proj.id, "B").await;
    let c = create_task(&d, &proj.id, "C").await;
    assert_eq!(
        lane_titles(&d, &proj.id, TaskStage::Backlog).await,
        ["A", "B", "C"]
    );

    // antes de A
    let moved: Task = call(
        &d,
        m::TASK_MOVE,
        json!({"id": c.id, "stage": "backlog", "before_id": a.id}),
    )
    .await;
    assert_eq!((moved.queue_pos, moved.stage), (0, TaskStage::Backlog));
    assert_eq!(
        lane_titles(&d, &proj.id, TaskStage::Backlog).await,
        ["C", "A", "B"]
    );

    // sem before_id: fim da raia
    let _: Task = call(&d, m::TASK_MOVE, json!({"id": a.id, "stage": "backlog"})).await;
    assert_eq!(
        lane_titles(&d, &proj.id, TaskStage::Backlog).await,
        ["C", "B", "A"]
    );

    // para outra raia: status queued, origem renumerada
    let to_todo: Task = call(&d, m::TASK_MOVE, json!({"id": b.id, "stage": "todo"})).await;
    assert_eq!(
        (to_todo.stage, to_todo.status),
        (TaskStage::Todo, TaskStatus::Queued)
    );
    assert_eq!(
        lane_titles(&d, &proj.id, TaskStage::Backlog).await,
        ["C", "A"]
    );
    let positions: Vec<i64> = {
        let all: Vec<Task> = call(&d, m::TASK_LIST, json!({"project_id": proj.id})).await;
        all.iter()
            .filter(|t| t.stage == TaskStage::Backlog)
            .map(|t| t.queue_pos)
            .collect()
    };
    assert_eq!(positions, [0, 1]);

    // volta para backlog: status idle
    let back: Task = call(&d, m::TASK_MOVE, json!({"id": b.id, "stage": "backlog"})).await;
    assert_eq!(back.status, TaskStatus::Idle);

    // raia final
    let done: Task = call(&d, m::TASK_MOVE, json!({"id": c.id, "stage": "done"})).await;
    assert_eq!(
        (done.stage, done.status, done.queue_pos),
        (TaskStage::Done, TaskStatus::Idle, 0)
    );

    // before_id fora da raia de destino e before_id == própria task: erro
    let e = call_err(
        &d,
        m::TASK_MOVE,
        json!({"id": a.id, "stage": "todo", "before_id": c.id}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let e = call_err(
        &d,
        m::TASK_MOVE,
        json!({"id": a.id, "stage": "todo", "before_id": a.id}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let e = call_err(
        &d,
        m::TASK_MOVE,
        json!({"id": "nao-existe", "stage": "todo"}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);

    let got: Value = call(&d, m::TASK_GET, json!({"id": b.id})).await;
    let events: Vec<TaskEvent> = serde_json::from_value(got["events"].clone()).unwrap();
    assert!(events
        .iter()
        .any(|e| e.kind == "moved" && e.message == "backlog → todo"));
}

#[tokio::test]
async fn task_update_fields_and_agent_config() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let t = create_task(&d, &proj.id, "Velha").await;

    let u: Task = call(
        &d,
        m::TASK_UPDATE,
        json!({
            "id": t.id, "title": "Nova", "description": "# corpo",
            "priority": "urgent", "base_branch": "feat/x",
            "agent_config": {"model": "opus"}
        }),
    )
    .await;
    assert_eq!(u.title, "Nova");
    assert_eq!(u.description, "# corpo");
    assert_eq!(u.priority, TaskPriority::Urgent);
    assert_eq!(u.base_branch, "feat/x");
    assert_eq!(u.agent_config, Some(json!({"model": "opus"})));
    assert!(u.updated_at >= t.updated_at);
    assert_eq!(u.stage, t.stage, "update não muda raia");

    // ausente = mantém; null = limpa
    let kept: Task = call(&d, m::TASK_UPDATE, json!({"id": t.id, "title": "Outra"})).await;
    assert_eq!(kept.agent_config, Some(json!({"model": "opus"})));
    let cleared: Task = call(
        &d,
        m::TASK_UPDATE,
        json!({"id": t.id, "agent_config": null}),
    )
    .await;
    assert_eq!(cleared.agent_config, None);

    let e = call_err(&d, m::TASK_UPDATE, json!({"id": t.id, "title": "  "})).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let e = call_err(
        &d,
        m::TASK_UPDATE,
        json!({"id": t.id, "base_branch": "a b"}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let e = call_err(
        &d,
        m::TASK_UPDATE,
        json!({"id": "nao-existe", "title": "x"}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);

    let got: Value = call(&d, m::TASK_GET, json!({"id": t.id})).await;
    let events: Vec<TaskEvent> = serde_json::from_value(got["events"].clone()).unwrap();
    assert_eq!(events.iter().filter(|e| e.kind == "updated").count(), 3);
}

#[tokio::test]
async fn task_attach_detach_copies_file_and_validates() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let src_dir = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let t = create_task(&d, &proj.id, "Com anexo").await;

    let src = src_dir.path().join("Briefing Final.PDF");
    std::fs::write(&src, "conteudo").unwrap();
    let mut notes = d.subscribe();
    let att: TaskAttachment = call(
        &d,
        m::TASK_ATTACH,
        json!({"task_id": t.id, "source_path": src}),
    )
    .await;
    assert_eq!(att.name, "Briefing Final.PDF");
    assert_eq!(att.mime, "application/pdf");
    assert_eq!(att.size, 8);
    assert_eq!(att.task_id, t.id);
    let stored = PathBuf::from(&att.path);
    assert!(stored.starts_with(data.path().join("attachments").join(&t.id)));
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), "conteudo");

    let params = wait_note(&mut notes, m::EV_TASK_UPDATED).await;
    assert_eq!(params["task"]["attachments"].as_array().unwrap().len(), 1);

    // mime por extensão; desconhecida = octet-stream
    let bin = src_dir.path().join("dados.bin");
    std::fs::write(&bin, [0u8, 1, 2]).unwrap();
    let att_bin: TaskAttachment = call(
        &d,
        m::TASK_ATTACH,
        json!({"task_id": t.id, "source_path": bin}),
    )
    .await;
    assert_eq!(att_bin.mime, "application/octet-stream");
    assert_eq!(att_bin.size, 3);

    // rejeições: diretório, inexistente, relativo, grande demais, task desconhecida
    for bad in [
        json!({"task_id": t.id, "source_path": src_dir.path()}),
        json!({"task_id": t.id, "source_path": src_dir.path().join("nao-existe")}),
        json!({"task_id": t.id, "source_path": "relativo.txt"}),
        json!({"task_id": "nao-existe", "source_path": src}),
    ] {
        let e = call_err(&d, m::TASK_ATTACH, bad.clone()).await;
        assert_eq!(e.code, RpcError::INVALID_PARAMS, "{bad}");
    }
    let big = src_dir.path().join("grande.bin");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(25 * 1024 * 1024 + 1)
        .unwrap();
    let e = call_err(
        &d,
        m::TASK_ATTACH,
        json!({"task_id": t.id, "source_path": big}),
    )
    .await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);

    let got: Value = call(&d, m::TASK_GET, json!({"id": t.id})).await;
    assert_eq!(got["task"]["attachments"].as_array().unwrap().len(), 2);

    // detach remove registro e arquivo
    let mut notes = d.subscribe();
    d.handle(m::TASK_DETACH, json!({"id": att.id}))
        .await
        .unwrap();
    assert!(!stored.exists());
    let params = wait_note(&mut notes, m::EV_TASK_UPDATED).await;
    assert_eq!(params["task"]["attachments"].as_array().unwrap().len(), 1);
    let e = call_err(&d, m::TASK_DETACH, json!({"id": att.id})).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
}

#[tokio::test]
async fn task_delete_removes_row_attachments_and_notifies() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let src_dir = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let t = create_task(&d, &proj.id, "Apagar").await;
    let src = src_dir.path().join("nota.md");
    std::fs::write(&src, "# nota").unwrap();
    let att: TaskAttachment = call(
        &d,
        m::TASK_ATTACH,
        json!({"task_id": t.id, "source_path": src}),
    )
    .await;
    let dir = data.path().join("attachments").join(&t.id);
    assert!(PathBuf::from(&att.path).exists());

    let mut notes = d.subscribe();
    let r: Value = call(&d, m::TASK_DELETE, json!({"id": t.id})).await;
    assert!(r.is_null());
    assert!(!dir.exists(), "pasta de anexos removida");
    let params = wait_note(&mut notes, m::EV_TASK_DELETED).await;
    assert_eq!(params["id"], json!(t.id));

    let e = call_err(&d, m::TASK_GET, json!({"id": t.id})).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let e = call_err(&d, m::TASK_DELETE, json!({"id": t.id})).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
}

#[tokio::test]
async fn git_branches_lists_current_first_and_checks_root() {
    let r = repo();
    git(r.path(), &["branch", "feat/a"]);
    git(r.path(), &["branch", "feat/b"]);
    let data = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let _: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    git(r.path(), &["checkout", "-q", "feat/b"]);
    let b: Vec<String> = call(&d, m::GIT_BRANCHES, json!({"root": r.path()})).await;
    assert_eq!(b, ["feat/b", "feat/a", "main"]);

    let other = tempfile::tempdir().unwrap();
    let e = call_err(&d, m::GIT_BRANCHES, json!({"root": other.path()})).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
}

// ---------- pipeline base (Fase 2) ----------

/// Espera o desfecho de um turno com limite de tempo.
async fn outcome(rx: tokio::sync::oneshot::Receiver<TurnOutcome>) -> TurnOutcome {
    tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .expect("turno não terminou")
        .expect("desfecho não enviado")
}

#[tokio::test]
async fn turn_outcome_carries_all_assistant_text_after_slot_is_free() {
    let r = repo();
    let d = fixture_daemon();
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let th: Thread = call(
        &d,
        m::THREAD_CREATE,
        json!({"project_id": proj.id, "worktree_path": proj.path}),
    )
    .await;

    // fixture: "Vou listar." + tool_use + "Pronto." -> texto do turno inteiro
    let (msg, rx) = d
        .start_turn_with_outcome(&th.id, "liste", &RunOptions::default())
        .unwrap();
    assert_eq!(msg.role, Role::User);
    let out = outcome(rx).await;
    assert_eq!(
        out,
        TurnOutcome {
            failed: false,
            text: "Vou listar.\nPronto.".into()
        }
    );

    // quando o desfecho chega, o slot já está livre e o estado gravado
    let t = d.store().get_thread(&th.id).unwrap();
    assert_eq!(t.state, ThreadState::Idle);
    let (_, rx) = d
        .start_turn_with_outcome(&th.id, "de novo", &RunOptions::default())
        .expect("slot liberado antes do envio do desfecho");
    assert!(!outcome(rx).await.failed);

    // thread.send continua igual por fora
    let _: Message = call(&d, m::THREAD_SEND, json!({"id": th.id, "text": "mais"})).await;
}

#[tokio::test]
async fn turn_outcome_is_failed_when_agent_cannot_start() {
    let r = repo();
    let d = Daemon::new(Store::in_memory().unwrap()).with_spec_hook(|mut s| {
        s.program = "/nao/existe/apex-agente".into();
        s
    });
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let th: Thread = call(
        &d,
        m::THREAD_CREATE,
        json!({"project_id": proj.id, "worktree_path": proj.path}),
    )
    .await;
    let (_, rx) = d
        .start_turn_with_outcome(&th.id, "x", &RunOptions::default())
        .unwrap();
    let out = outcome(rx).await;
    assert!(out.failed);
    assert_eq!(out.text, "");
    assert_eq!(
        d.store().get_thread(&th.id).unwrap().state,
        ThreadState::Error
    );
}

#[tokio::test]
async fn thread_list_hides_task_threads_and_task_get_has_new_shape() {
    let r = repo();
    let data = tempfile::tempdir().unwrap();
    let d = tasks_daemon(data.path());
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": r.path()})).await;
    let t = create_task(&d, &proj.id, "Com pipeline").await;

    let free: Thread = call(
        &d,
        m::THREAD_CREATE,
        json!({"project_id": proj.id, "worktree_path": proj.path, "title": "livre"}),
    )
    .await;
    let tt = d
        .store()
        .create_task_thread(
            &proj.id,
            &t.id,
            TaskStage::Research,
            &proj.path,
            AgentKind::Claude,
            Some("#1 Pesquisa"),
        )
        .unwrap();
    let art = d
        .store()
        .add_artifact(
            &t.id,
            TaskStage::Research,
            "research",
            "análise",
            Some(&tt.id),
        )
        .unwrap();

    let listed: Vec<Thread> = call(&d, m::THREAD_LIST, json!({"project_id": proj.id})).await;
    assert_eq!(listed.len(), 1, "thread de task não aparece em thread.list");
    assert_eq!(listed[0].id, free.id);
    assert_eq!(listed[0].task_id, None);
    // JSON de thread livre não carrega os campos novos
    let raw = serde_json::to_value(&listed[0]).unwrap();
    assert!(raw.get("task_id").is_none() && raw.get("stage").is_none());

    let got: Value = call(&d, m::TASK_GET, json!({"id": t.id})).await;
    assert_eq!(got["task"]["id"], json!(t.id));
    assert!(got["events"].is_array());
    let artifacts: Vec<apex_protocol::TaskArtifact> =
        serde_json::from_value(got["artifacts"].clone()).unwrap();
    assert_eq!(artifacts, vec![art]);
    let threads: Vec<apex_protocol::TaskThreadRef> =
        serde_json::from_value(got["threads"].clone()).unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].id, tt.id);
    assert_eq!(threads[0].stage, TaskStage::Research);
    assert_eq!(threads[0].agent, AgentKind::Claude);
    assert_eq!(threads[0].state, ThreadState::Idle);
    assert_eq!(got["threads"][0]["state"], "idle");

    // task sem artefatos/threads: listas vazias, não ausentes
    let other = create_task(&d, &proj.id, "Sem nada").await;
    let got: Value = call(&d, m::TASK_GET, json!({"id": other.id})).await;
    assert_eq!(got["artifacts"], json!([]));
    assert_eq!(got["threads"], json!([]));
}

#[tokio::test]
async fn settings_pipeline_persists_and_old_settings_still_work() {
    let d = fixture_daemon();
    let base = json!({"default_agent": "codex", "theme": "light", "worktree_root": "../wt"});

    // settings antigos (sem pipeline) continuam aceitos e recebem os padrões
    let s: Settings = call(&d, m::SETTINGS_SET, base.clone()).await;
    assert_eq!(s.pipeline, PipelineSettings::default());
    let got: Settings = call(&d, m::SETTINGS_GET, json!(null)).await;
    assert_eq!(got, s);

    let mut with = base.clone();
    with["pipeline"] = json!({
        "max_concurrent": 3,
        "stages": {"research": {"agent": "gemini", "effort": "high"}}
    });
    let s: Settings = call(&d, m::SETTINGS_SET, with).await;
    assert_eq!(s.pipeline.max_concurrent, 3);
    assert_eq!(s.pipeline.max_review_attempts, 3, "campo ausente = padrão");
    let got: Settings = call(&d, m::SETTINGS_GET, json!(null)).await;
    assert_eq!(got.pipeline.max_concurrent, 3);
    let r = &got.pipeline.stages[&PipelineStage::Research];
    assert_eq!(
        (r.agent, r.effort),
        (Some(AgentKind::Gemini), Some(Effort::High))
    );

    // max_concurrent < 1 é recusado e nada muda
    let mut zero = base;
    zero["pipeline"] = json!({"max_concurrent": 0});
    let e = call_err(&d, m::SETTINGS_SET, zero).await;
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    let got: Settings = call(&d, m::SETTINGS_GET, json!(null)).await;
    assert_eq!(got.pipeline.max_concurrent, 3);
}

#[tokio::test]
async fn project_pipeline_config_via_project_add_and_protocol_version() {
    let r = repo();
    let d = fixture_daemon();
    let ping: Value = call(&d, m::PING, json!(null)).await;
    assert_eq!(ping["protocol"], apex_protocol::PROTOCOL_VERSION);

    // config de projeto é validada de forma estrita: etapa desconhecida é erro
    let bad = d
        .handle(
            m::PROJECT_ADD,
            json!({"path": r.path(), "pipeline_config": {"lixo": {}}}),
        )
        .await
        .expect_err("etapa desconhecida");
    assert_eq!(bad.code, RpcError::INVALID_PARAMS);

    let proj: Project = call(
        &d,
        m::PROJECT_ADD,
        json!({"path": r.path(), "pipeline_config": {"review": {"effort": "low"}}}),
    )
    .await;
    let cfg = proj.pipeline_config.expect("pipeline_config do projeto");
    assert_eq!(cfg[&PipelineStage::Review].effort, Some(Effort::Low));
    assert_eq!(cfg.len(), 1);
    let listed: Vec<Project> = call(&d, m::PROJECT_LIST, json!(null)).await;
    assert_eq!(listed[0].pipeline_config, Some(cfg));
}

#[tokio::test]
async fn slow_client_gets_resync_after_dropped_notifications() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let d = fixture_daemon();
    // buffer minúsculo e ninguém lendo: o escritor trava e o canal de notificações estoura
    let (client, server) = tokio::io::duplex(64);
    tokio::spawn(apexd::handle_conn(d.clone(), server));
    let st: Value = call(&d, m::SETTINGS_GET, Value::Null).await;
    for _ in 0..1500 {
        let _: Value = call(&d, m::SETTINGS_SET, st.clone()).await;
    }
    let mut lines = BufReader::new(client).lines();
    let found = tokio::time::timeout(Duration::from_secs(10), async {
        while let Ok(Some(l)) = lines.next_line().await {
            if l.contains(m::EV_RESYNC) {
                return true;
            }
        }
        false
    })
    .await
    .expect("sem resync");
    assert!(found, "cliente lento deve receber daemon.resync");
}
