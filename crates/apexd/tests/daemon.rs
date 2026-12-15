use std::path::Path;
use std::process::Command;
use std::time::Duration;

use apex_core::Store;
use apex_protocol::{methods as m, Message, Project, Role, Thread, Worktree};
use apexd::Daemon;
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
