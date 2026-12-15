//! Testes da pipeline de tasks (Fase 2): scheduler, etapas, aprovação, cancelamento.
//! Os turnos rodam `cat` sobre um fixture do adapter Claude (ou `sh`/`false` para
//! simular demora e falha), sem chamar a CLI de verdade.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
mod support;

use apex_agents::CommandSpec;
use apex_core::Store;
use apex_protocol::{
    methods as m, PipelineStatus, Project, Role, RpcError, Settings, Task, TaskArtifact, TaskEvent,
    TaskStage, TaskStatus, TaskThreadRef, Thread, ThreadState,
};
use apexd::Daemon;
use serde_json::{json, Value};

const TICK: Duration = Duration::from_millis(50);
const FIXTURE_TEXT: &str = "Vou listar.\nPronto.";

// ---------- helpers ----------

fn fixture() -> String {
    format!(
        "{}/../apex-agents/tests/fixtures/claude.jsonl",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// Turno normal: `cat` no fixture do Claude.
fn cat_spec(mut s: CommandSpec) -> CommandSpec {
    s.program = "cat".into();
    s.args = vec![fixture()];
    s
}

/// Turno que demora `secs` antes de responder.
fn slow(secs: f32) -> impl Fn(CommandSpec) -> CommandSpec + Send + Sync + 'static {
    move |mut s| {
        s.program = "sh".into();
        s.args = vec!["-c".into(), format!("sleep {secs}; cat '{}'", fixture())];
        s
    }
}

/// Turno que falha (sai com código 1 e sem saída).
fn fail_spec(mut s: CommandSpec) -> CommandSpec {
    s.program = "false".into();
    s.args = vec![];
    s
}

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

fn new_daemon(
    data: &Path,
    hook: impl Fn(CommandSpec) -> CommandSpec + Send + Sync + 'static,
) -> Daemon {
    Daemon::new(Store::in_memory().unwrap())
        .with_attachments_dir(data.join("attachments"))
        .with_pipeline_tick(TICK)
        .with_spec_hook(hook)
}

struct Env {
    _repo: tempfile::TempDir,
    data: tempfile::TempDir,
    d: Daemon,
    proj: Project,
}

/// Projeto + daemon com o scheduler iniciado. Worktrees vão para `data/wt`.
async fn env(max: u32, hook: impl Fn(CommandSpec) -> CommandSpec + Send + Sync + 'static) -> Env {
    env_with_timeout(max, hook, None).await
}

async fn env_with_timeout(
    max: u32,
    hook: impl Fn(CommandSpec) -> CommandSpec + Send + Sync + 'static,
    stage_timeout: Option<Duration>,
) -> Env {
    let repo = repo();
    let data = tempfile::tempdir().unwrap();
    let mut d = new_daemon(data.path(), hook);
    if let Some(limit) = stage_timeout {
        d = d.with_stage_timeout(limit);
    }
    let d = d.with_github(support::publication_fixture(repo.path(), data.path()));
    let proj: Project = call(&d, m::PROJECT_ADD, json!({"path": repo.path()})).await;
    set_max(&d, data.path(), max).await;
    d.start_pipeline();
    Env {
        _repo: repo,
        data,
        d,
        proj,
    }
}

async fn set_max(d: &Daemon, data: &Path, max: u32) {
    let _: Settings = call(
        d,
        m::SETTINGS_SET,
        json!({
            "default_agent": "claude",
            "theme": "dark",
            "worktree_root": data.join("wt").to_string_lossy(),
            "pipeline": {"max_concurrent": max}
        }),
    )
    .await;
}

async fn call<T: serde::de::DeserializeOwned>(d: &Daemon, method: &str, params: Value) -> T {
    serde_json::from_value(
        d.handle(method, params)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e:?}")),
    )
    .unwrap()
}

async fn call_err(d: &Daemon, method: &str, params: Value) -> RpcError {
    d.handle(method, params).await.expect_err(method)
}

/// Espera a condição (checada a cada 20 ms) por no máximo 5 s.
async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeout esperando: {what}"));
}

async fn create_todo(e: &Env, title: &str) -> Task {
    call(
        &e.d,
        m::TASK_CREATE,
        json!({"project_id": e.proj.id, "title": title, "stage": "todo",
               "description": "Descrição da demanda"}),
    )
    .await
}

fn task(d: &Daemon, id: &str) -> Task {
    d.store().get_task(id).unwrap()
}

fn artifacts(d: &Daemon, id: &str) -> Vec<TaskArtifact> {
    d.store().list_artifacts(id).unwrap()
}

fn threads(d: &Daemon, id: &str) -> Vec<TaskThreadRef> {
    d.store().list_task_threads(id).unwrap()
}

fn events(d: &Daemon, id: &str) -> Vec<TaskEvent> {
    d.store().task_events(id).unwrap()
}

fn is(t: &Task, stage: TaskStage, status: TaskStatus) -> bool {
    t.stage == stage && t.status == status
}

async fn wait_awaiting(d: &Daemon, id: &str) {
    wait_until("aguardando aprovação", || {
        is(
            &task(d, id),
            TaskStage::AwaitingApproval,
            TaskStatus::WaitingHuman,
        )
    })
    .await;
}

async fn wait_error(d: &Daemon, id: &str) {
    wait_until("erro", || task(d, id).status == TaskStatus::Error).await;
}

fn same_dir(a: &str, b: &Path) -> bool {
    match (Path::new(a).canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Primeira mensagem do usuário na thread (é o prompt enviado à etapa).
fn prompt_of(d: &Daemon, thread_id: &str) -> String {
    d.store()
        .messages(thread_id)
        .unwrap()
        .into_iter()
        .find(|m| m.role == Role::User)
        .expect("prompt da etapa")
        .content
}

// ---------- fluxo completo ----------

#[tokio::test]
async fn todo_runs_research_then_planning_until_awaiting_approval() {
    let e = env(2, cat_spec).await;
    let d = &e.d;
    let t = create_todo(&e, "Tela de login").await;
    wait_awaiting(d, &t.id).await;
    let t = task(d, &t.id);

    // worktree e branch da task
    let branch = t.branch.clone().expect("branch");
    assert!(branch.starts_with("apex/task-1-tela-de-login"), "{branch}");
    let wt = PathBuf::from(t.worktree_path.clone().expect("worktree"));
    assert!(wt.join(".git").exists(), "worktree criada a partir da base");
    let registered = apex_git::list_worktrees(Path::new(&e.proj.path)).unwrap();
    assert!(registered.iter().any(|w| same_dir(&w.path, &wt)));
    assert!(apex_git::branch_exists(Path::new(&e.proj.path), &branch));

    // artefatos: resultado de cada etapa = texto final do agente
    let arts = artifacts(d, &t.id);
    let got: Vec<(&str, i64, &str)> = arts
        .iter()
        .map(|a| (a.kind.as_str(), a.version, a.content.as_str()))
        .collect();
    assert_eq!(
        got,
        [("research", 1, FIXTURE_TEXT), ("plan", 1, FIXTURE_TEXT)]
    );
    assert_eq!(arts[0].stage, TaskStage::Research);
    assert_eq!(arts[1].stage, TaskStage::Planning);

    // threads de etapa, fora de thread.list
    let th = threads(d, &t.id);
    assert_eq!(
        th.iter().map(|x| x.stage).collect::<Vec<_>>(),
        [TaskStage::Research, TaskStage::Planning]
    );
    assert!(th.iter().all(|x| x.state == ThreadState::Idle));
    let listed: Vec<Thread> = call(d, m::THREAD_LIST, json!({"project_id": e.proj.id})).await;
    assert!(listed.is_empty());

    // prompts: pesquisa traz a demanda; planejamento traz o resultado da pesquisa
    let p_research = prompt_of(d, &th[0].id);
    assert!(p_research.contains("## Demanda #1: Tela de login"));
    assert!(p_research.contains("Descrição da demanda"));
    assert!(p_research.contains("NÃO altere, crie, mova nem apague arquivos"));
    let p_plan = prompt_of(d, &th[1].id);
    assert!(p_plan.contains(&format!("## Resultado da pesquisa\n{FIXTURE_TEXT}")));
    assert!(!p_plan.contains("## Plano anterior"));

    // histórico e status do scheduler
    let kinds: Vec<String> = events(d, &t.id).into_iter().map(|e| e.kind).collect();
    for k in [
        "created",
        "worktree_created",
        "stage_started",
        "stage_finished",
    ] {
        assert!(
            kinds.iter().any(|x| x == k),
            "evento {k} ausente: {kinds:?}"
        );
    }
    let st: PipelineStatus = call(d, m::PIPELINE_STATUS, json!({})).await;
    assert_eq!(
        (st.max_concurrent, st.running, st.queued, st.active.len()),
        (2, 0, 0, 0)
    );
}

#[tokio::test]
async fn request_changes_replans_with_feedback_and_returns_to_approval() {
    let e = env(2, cat_spec).await;
    let d = &e.d;
    let t = create_todo(&e, "Pagamentos").await;
    wait_awaiting(d, &t.id).await;

    let err = call_err(
        d,
        m::TASK_REQUEST_CHANGES,
        json!({"id": t.id, "feedback": "   "}),
    )
    .await;
    assert_eq!(err.code, RpcError::INVALID_PARAMS);

    let back: Task = call(
        d,
        m::TASK_REQUEST_CHANGES,
        json!({"id": t.id, "feedback": "Use o SDK oficial."}),
    )
    .await;
    assert_eq!(
        (back.stage, back.status),
        (TaskStage::Planning, TaskStatus::Queued)
    );

    wait_until("plano v2 e aprovação", || {
        is(
            &task(d, &t.id),
            TaskStage::AwaitingApproval,
            TaskStatus::WaitingHuman,
        ) && artifacts(d, &t.id)
            .iter()
            .any(|a| a.kind == "plan" && a.version == 2)
    })
    .await;

    let arts = artifacts(d, &t.id);
    let kinds: Vec<(&str, i64)> = arts.iter().map(|a| (a.kind.as_str(), a.version)).collect();
    assert_eq!(
        kinds,
        [("research", 1), ("plan", 1), ("feedback", 1), ("plan", 2)]
    );
    assert_eq!(arts[2].content, "Use o SDK oficial.");
    assert_eq!(arts[2].thread_id, None, "feedback não vem de thread");

    // o novo planejamento recebe o plano anterior e o feedback; a pesquisa não roda de novo
    let th = threads(d, &t.id);
    assert_eq!(
        th.iter().filter(|x| x.stage == TaskStage::Research).count(),
        1
    );
    let plan_threads: Vec<&TaskThreadRef> = th
        .iter()
        .filter(|x| x.stage == TaskStage::Planning)
        .collect();
    assert_eq!(plan_threads.len(), 2);
    let p2 = prompt_of(d, &plan_threads[1].id);
    assert!(
        p2.contains(&format!("## Plano anterior\n{FIXTURE_TEXT}")),
        "{p2}"
    );
    assert!(p2.contains("## Feedback do usuário sobre o plano anterior\nUse o SDK oficial."));
}

#[tokio::test]
async fn approve_runs_implementation_and_review_until_pull_request() {
    let e = env(2, |s| development_spec(s, APPROVED)).await;
    let d = &e.d;
    let t = create_todo(&e, "Aprovar").await;
    wait_awaiting(d, &t.id).await;

    let err = call_err(d, m::TASK_RETRY, json!({"id": t.id})).await;
    assert_eq!(err.code, RpcError::INVALID_PARAMS, "retry só com erro");

    let ok: Task = call(d, m::TASK_APPROVE, json!({"id": t.id})).await;
    assert_eq!(
        (ok.stage, ok.status),
        (TaskStage::Implementing, TaskStatus::Queued)
    );

    wait_pr(d, &t.id).await;
    let now = task(d, &t.id);
    assert!(is(&now, TaskStage::PullRequest, TaskStatus::WaitingHuman));
    assert_eq!(now.review_attempts, 1);
    assert_eq!(
        threads(d, &t.id)
            .iter()
            .map(|t| t.stage)
            .collect::<Vec<_>>(),
        [
            TaskStage::Research,
            TaskStage::Planning,
            TaskStage::Implementing,
            TaskStage::Review
        ]
    );
    assert_eq!(
        artifacts(d, &t.id)
            .iter()
            .map(|a| (a.kind.as_str(), a.version))
            .collect::<Vec<_>>(),
        [
            ("research", 1),
            ("plan", 1),
            ("implementation", 1),
            ("review", 1),
            ("pr_body", 1)
        ]
    );
    let wt = PathBuf::from(now.worktree_path.unwrap());
    assert_eq!(
        std::fs::read_to_string(wt.join("feature.txt")).unwrap(),
        "implementado\n"
    );
    assert!(!Path::new(&e.proj.path).join("feature.txt").exists());
    assert!(events(d, &t.id).iter().any(|e| e.kind == "approved"));

    let err = call_err(d, m::TASK_APPROVE, json!({"id": t.id})).await;
    assert_eq!(
        err.code,
        RpcError::INVALID_PARAMS,
        "aprovar só aguardando aprovação"
    );
    wait_idle(d).await;
    let st: PipelineStatus = call(d, m::PIPELINE_STATUS, json!({})).await;
    assert_eq!((st.running, st.queued), (0, 0));
}

#[tokio::test]
async fn agent_failure_sets_error_and_retry_restarts_the_stage() {
    let fail_next = Arc::new(AtomicBool::new(true));
    let flag = fail_next.clone();
    let e = env(2, move |s| {
        if flag.swap(false, Ordering::SeqCst) {
            fail_spec(s)
        } else {
            cat_spec(s)
        }
    })
    .await;
    let d = &e.d;
    let t = create_todo(&e, "Falha").await;
    wait_error(d, &t.id).await;

    let failed = task(d, &t.id);
    assert_eq!(failed.stage, TaskStage::Research);
    let msg = failed.error.clone().expect("mensagem de erro");
    assert!(msg.contains("false"), "{msg}");
    assert!(artifacts(d, &t.id).is_empty());
    let th = threads(d, &t.id);
    assert_eq!(th.len(), 1);
    assert_eq!(th[0].state, ThreadState::Error);
    assert!(events(d, &t.id).iter().any(|e| e.kind == "stage_failed"));

    let back: Task = call(d, m::TASK_RETRY, json!({"id": t.id})).await;
    assert_eq!(
        (back.stage, back.status),
        (TaskStage::Research, TaskStatus::Queued)
    );
    assert_eq!(back.error, None);

    wait_awaiting(d, &t.id).await;
    let now = task(d, &t.id);
    assert_eq!(now.error, None);
    assert_eq!(
        threads(d, &t.id).len(),
        3,
        "pesquisa falha + pesquisa + planejamento"
    );
    assert_eq!(artifacts(d, &t.id).len(), 2);
}

#[tokio::test]
async fn hung_agent_is_cancelled_after_the_stage_timeout_and_frees_the_slot() {
    let e = env_with_timeout(1, slow(60.0), Some(Duration::from_millis(400))).await;
    let d = &e.d;
    let t = create_todo(&e, "Travado").await;
    wait_error(d, &t.id).await;
    let failed = task(d, &t.id);
    let msg = failed.error.expect("mensagem de erro");
    assert!(msg.contains("limite"), "{msg}");
    wait_idle(d).await; // a vaga volta para o scheduler
}

#[tokio::test]
async fn worktree_failure_marks_error_without_worktree() {
    let e = env(2, cat_spec).await;
    let d = &e.d;
    let t: Task = call(
        d,
        m::TASK_CREATE,
        json!({"project_id": e.proj.id, "title": "Sem base", "stage": "todo",
               "base_branch": "nao-existe"}),
    )
    .await;
    wait_error(d, &t.id).await;
    let now = task(d, &t.id);
    assert_eq!(
        (now.stage, now.status),
        (TaskStage::Todo, TaskStatus::Error)
    );
    assert_eq!(
        now.error.as_deref(),
        Some("branch base não encontrada: nao-existe")
    );
    assert!(now.worktree_path.is_none() && now.branch.is_none());
    assert!(threads(d, &t.id).is_empty());
}

#[tokio::test]
async fn attachments_are_copied_to_worktree_and_hidden_from_git() {
    let e = env(2, cat_spec).await;
    let d = &e.d;
    // anexa antes de sair de backlog: a cópia é feita ao preparar a worktree
    let t: Task = call(
        d,
        m::TASK_CREATE,
        json!({"project_id": e.proj.id, "title": "Com anexo"}),
    )
    .await;
    let src = e.data.path().join("notas.txt");
    std::fs::write(&src, "conteúdo").unwrap();
    let att: apex_protocol::TaskAttachment = call(
        d,
        m::TASK_ATTACH,
        json!({"task_id": t.id, "source_path": src}),
    )
    .await;
    let _: Task = call(d, m::TASK_MOVE, json!({"id": t.id, "stage": "todo"})).await;
    wait_awaiting(d, &t.id).await;

    let now = task(d, &t.id);
    let wt = PathBuf::from(now.worktree_path.unwrap());
    let file = Path::new(&att.path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let copied = wt.join(".apex/attachments").join(&file);
    assert_eq!(std::fs::read_to_string(copied).unwrap(), "conteúdo");

    let th = threads(d, &t.id);
    let p = prompt_of(d, &th[0].id);
    assert!(p.contains(&format!("`.apex/attachments/{file}`")), "{p}");

    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&wt)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&status.stdout);
    assert!(
        !out.contains(".apex"),
        "pasta .apex não deve aparecer no git: {out}"
    );
}

// ---------- scheduler ----------

#[tokio::test]
async fn max_concurrent_one_starts_second_task_only_after_first_releases_slot() {
    let e = env(1, slow(0.4)).await;
    let d = &e.d;
    let a = create_todo(&e, "Primeira").await;
    let b = create_todo(&e, "Segunda").await;

    wait_until("primeira em pesquisa", || {
        is(&task(d, &a.id), TaskStage::Research, TaskStatus::Running)
    })
    .await;
    let st: PipelineStatus = call(d, m::PIPELINE_STATUS, json!({})).await;
    assert_eq!((st.max_concurrent, st.running, st.queued), (1, 1, 1));
    assert_eq!(st.active, vec![a.id.clone()]);
    assert!(is(&task(d, &b.id), TaskStage::Todo, TaskStatus::Queued));

    // enquanto a primeira não libera a vaga, a segunda nunca roda
    wait_until("primeira aguardando aprovação", || {
        let ta = task(d, &a.id);
        let tb = task(d, &b.id);
        assert!(
            !(ta.status == TaskStatus::Running && tb.status == TaskStatus::Running),
            "duas tasks rodando com max_concurrent = 1"
        );
        is(&ta, TaskStage::AwaitingApproval, TaskStatus::WaitingHuman)
    })
    .await;
    wait_awaiting(d, &b.id).await;
    assert_eq!(artifacts(d, &b.id).len(), 2);
}

#[tokio::test]
async fn raising_max_concurrent_applies_on_the_spot() {
    let e = env(1, slow(1.0)).await;
    let d = &e.d;
    let a = create_todo(&e, "Longa").await;
    let b = create_todo(&e, "Esperando vaga").await;
    wait_until("primeira rodando", || {
        is(&task(d, &a.id), TaskStage::Research, TaskStatus::Running)
    })
    .await;
    assert!(task(d, &b.id).status == TaskStatus::Queued);

    set_max(d, e.data.path(), 2).await;
    wait_until("segunda entra sem esperar a primeira", || {
        let ta = task(d, &a.id);
        let tb = task(d, &b.id);
        assert!(ta.status == TaskStatus::Running || ta.status == TaskStatus::WaitingHuman);
        tb.status == TaskStatus::Running && ta.status == TaskStatus::Running
    })
    .await;
    let st: PipelineStatus = call(d, m::PIPELINE_STATUS, json!({})).await;
    assert_eq!((st.max_concurrent, st.running), (2, 2));
}

#[tokio::test]
async fn daemon_restart_requeues_running_tasks() {
    let repo = repo();
    let data = tempfile::tempdir().unwrap();
    let db = data.path().join("apex.db");
    let id = {
        let d = Daemon::open(&db).unwrap();
        let p: Project = call(&d, m::PROJECT_ADD, json!({"path": repo.path()})).await;
        let t: Task = call(
            &d,
            m::TASK_CREATE,
            json!({"project_id": p.id, "title": "Interrompida"}),
        )
        .await;
        d.store()
            .set_task_stage_status(&t.id, TaskStage::Research, TaskStatus::Running, None)
            .unwrap();
        t.id
    };
    // "reinício": reabrir o banco recoloca a task na fila, na mesma etapa
    let d = Daemon::open(&db).unwrap();
    let t = task(&d, &id);
    assert!(is(&t, TaskStage::Research, TaskStatus::Queued));
    assert_eq!(events(&d, &id).last().unwrap().kind, "requeued");
}

// ---------- cancelamento e movimentação ----------

#[tokio::test]
async fn reordering_running_task_preserves_execution_and_reaches_approval() {
    let e = env(1, slow(0.3)).await;
    let t = create_todo(&e, "Reordenar em execução").await;
    wait_until("pesquisa iniciada", || {
        is(&task(&e.d, &t.id), TaskStage::Research, TaskStatus::Running)
    })
    .await;
    let reordered: Task = call(&e.d, m::TASK_MOVE, json!({"id": t.id, "stage": "research"})).await;
    assert_eq!(reordered.status, TaskStatus::Running);
    wait_awaiting(&e.d, &t.id).await;
    assert_eq!(artifacts(&e.d, &t.id).len(), 2);
}

#[tokio::test]
async fn reordering_failed_task_preserves_error_until_retry() {
    let e = env(1, fail_spec).await;
    let t = create_todo(&e, "Reordenar com erro").await;
    wait_error(&e.d, &t.id).await;
    let failed = task(&e.d, &t.id);
    let reordered: Task = call(&e.d, m::TASK_MOVE, json!({"id": t.id, "stage": "research"})).await;
    assert_eq!(reordered.status, TaskStatus::Error);
    assert_eq!(reordered.error, failed.error);
}

#[tokio::test]
async fn cancel_stops_the_running_turn_and_keeps_the_worktree() {
    let e = env(1, slow(2.0)).await;
    let d = &e.d;
    let t = create_todo(&e, "Cancelar").await;
    wait_until("em pesquisa", || {
        is(&task(d, &t.id), TaskStage::Research, TaskStatus::Running)
    })
    .await;
    let wt = PathBuf::from(task(d, &t.id).worktree_path.expect("worktree criada"));

    let c: Task = call(d, m::TASK_CANCEL, json!({"id": t.id})).await;
    assert_eq!(
        (c.stage, c.status, c.error.clone()),
        (TaskStage::Canceled, TaskStatus::Idle, None)
    );
    assert!(wt.exists(), "worktree preservada");

    // a etapa interrompida não grava resultado nem sobrescreve o cancelamento
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(is(&task(d, &t.id), TaskStage::Canceled, TaskStatus::Idle));
    assert!(artifacts(d, &t.id).is_empty());
    wait_idle(d).await;

    let err = call_err(d, m::TASK_CANCEL, json!({"id": t.id})).await;
    assert_eq!(
        err.code,
        RpcError::INVALID_PARAMS,
        "não está mais em andamento"
    );
    assert!(events(d, &t.id).iter().any(|e| e.kind == "canceled"));
}

/// Espera o scheduler não ter nenhum worker ativo.
async fn wait_idle(d: &Daemon) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let st: PipelineStatus = call(d, m::PIPELINE_STATUS, json!({})).await;
            if st.running == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("worker ainda ativo");
}

#[tokio::test]
async fn moving_active_task_out_of_its_lane_cancels_the_run() {
    let e = env(1, slow(2.0)).await;
    let d = &e.d;
    let t = create_todo(&e, "Sai da pipeline").await;
    wait_until("em pesquisa", || {
        is(&task(d, &t.id), TaskStage::Research, TaskStatus::Running)
    })
    .await;

    let moved: Task = call(d, m::TASK_MOVE, json!({"id": t.id, "stage": "backlog"})).await;
    assert_eq!(
        (moved.stage, moved.status),
        (TaskStage::Backlog, TaskStatus::Idle)
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    let now = task(d, &t.id);
    assert!(
        is(&now, TaskStage::Backlog, TaskStatus::Idle),
        "não sobrescreve a movimentação"
    );
    assert!(artifacts(d, &t.id).is_empty());
    wait_idle(d).await;
}

#[tokio::test]
async fn move_into_pipeline_lanes_is_rejected_but_reorder_is_allowed() {
    let e = env(1, cat_spec).await;
    let d = &e.d;
    let t: Task = call(
        d,
        m::TASK_CREATE,
        json!({"project_id": e.proj.id, "title": "Manual"}),
    )
    .await;
    for stage in [
        "research",
        "planning",
        "awaiting_approval",
        "implementing",
        "review",
        "pull_request",
    ] {
        let err = call_err(d, m::TASK_MOVE, json!({"id": t.id, "stage": stage})).await;
        assert_eq!(err.code, RpcError::INVALID_PARAMS, "{stage}");
        assert_eq!(err.message, "etapa controlada pela pipeline", "{stage}");
    }
    assert_eq!(task(d, &t.id).stage, TaskStage::Backlog);

    // raias manuais e reordenação dentro da própria raia continuam válidas
    let done: Task = call(d, m::TASK_MOVE, json!({"id": t.id, "stage": "done"})).await;
    assert_eq!(done.stage, TaskStage::Done);
    let back: Task = call(d, m::TASK_MOVE, json!({"id": t.id, "stage": "backlog"})).await;
    assert_eq!(back.stage, TaskStage::Backlog);
}

#[tokio::test]
async fn controls_reject_tasks_in_wrong_state_and_unknown_ids() {
    let e = env(1, cat_spec).await;
    let d = &e.d;
    let t: Task = call(
        d,
        m::TASK_CREATE,
        json!({"project_id": e.proj.id, "title": "Parada"}),
    )
    .await;
    for (method, params) in [
        (m::TASK_APPROVE, json!({"id": t.id})),
        (
            m::TASK_REQUEST_CHANGES,
            json!({"id": t.id, "feedback": "x"}),
        ),
        (m::TASK_CANCEL, json!({"id": t.id})),
        (m::TASK_RETRY, json!({"id": t.id})),
        (m::TASK_APPROVE, json!({"id": "nao-existe"})),
    ] {
        let err = call_err(d, method, params).await;
        assert_eq!(err.code, RpcError::INVALID_PARAMS, "{method}");
    }
}

// ---------- Fase 3: implementação e review ----------

const APPROVED: &str = "Revisado.\n<apex-result>{\"verdict\":\"approved\",\"summary\":\"Critérios atendidos\",\"findings\":[]}</apex-result>";
const REJECTED: &str = "Correções necessárias.\n<apex-result>{\"verdict\":\"changes_requested\",\"summary\":\"Falta validar entrada\",\"findings\":[\"Tratar entrada vazia\"]}</apex-result>";

fn is_stage(s: &CommandSpec, stage: &str) -> bool {
    s.args
        .iter()
        .any(|a| a.starts_with(&format!("Você é o agente de {stage}")))
}

/// Substitui apenas a CLI. O processo escreve de verdade dentro da worktree.
fn text_spec(mut s: CommandSpec, text: &str, script: &str) -> CommandSpec {
    let line = json!({"type":"assistant", "message":{"content":[{"type":"text", "text":text}]}})
        .to_string();
    s.program = "sh".into();
    s.args = vec!["-c".into(), script.into(), "apex-test".into(), line];
    s
}

fn development_spec(s: CommandSpec, review: &str) -> CommandSpec {
    if is_stage(&s, "IMPLEMENTAÇÃO") {
        text_spec(
            s,
            "Implementação concluída e testes executados.",
            "printf 'implementado\\n' > feature.txt; printf '%s\\n' \"$1\"",
        )
    } else if is_stage(&s, "REVIEW") {
        text_spec(s, review, "printf '%s\\n' \"$1\"")
    } else {
        cat_spec(s)
    }
}

async fn approve_task(e: &Env, title: &str) -> Task {
    let t = create_todo(e, title).await;
    wait_awaiting(&e.d, &t.id).await;
    call(&e.d, m::TASK_APPROVE, json!({"id":t.id})).await
}

async fn wait_pr(d: &Daemon, id: &str) {
    wait_until("aguardando PR", || {
        is(
            &task(d, id),
            TaskStage::PullRequest,
            TaskStatus::WaitingHuman,
        )
    })
    .await;
}

#[tokio::test]
async fn review_rejection_feeds_correction_and_approved_plan_to_next_implementation() {
    let first = Arc::new(AtomicBool::new(true));
    let e = env(1, move |s| {
        let review = if is_stage(&s, "REVIEW") && first.swap(false, Ordering::SeqCst) {
            REJECTED
        } else {
            APPROVED
        };
        development_spec(s, review)
    })
    .await;
    let mut settings = e.d.store().settings().unwrap();
    settings.pipeline.max_review_attempts = 2;
    e.d.store().save_settings(&settings).unwrap();
    let t = approve_task(&e, "Corrigir após review").await;
    wait_pr(&e.d, &t.id).await;
    assert_eq!(task(&e.d, &t.id).review_attempts, 2);
    let implementations: Vec<_> = threads(&e.d, &t.id)
        .into_iter()
        .filter(|t| t.stage == TaskStage::Implementing)
        .collect();
    assert_eq!(implementations.len(), 2);
    let prompt = prompt_of(&e.d, &implementations[1].id);
    assert!(
        prompt.contains("## Plano aprovado\nVou listar.\nPronto."),
        "{prompt}"
    );
    assert!(prompt.contains("Tratar entrada vazia"), "{prompt}");
    assert!(prompt.contains(".apex/attachments"));
    assert_eq!(
        artifacts(&e.d, &t.id)
            .iter()
            .filter(|a| a.kind == "review")
            .count(),
        2
    );
    assert!(events(&e.d, &t.id)
        .iter()
        .any(|e| e.kind == "review_rejected"));
}

#[tokio::test]
async fn review_limit_blocks_releases_slot_and_human_retry_restarts_implementation() {
    let allow = Arc::new(AtomicBool::new(false));
    let flag = allow.clone();
    let e = env(1, move |s| {
        development_spec(
            s,
            if flag.load(Ordering::SeqCst) {
                APPROVED
            } else {
                REJECTED
            },
        )
    })
    .await;
    let mut settings = e.d.store().settings().unwrap();
    settings.pipeline.max_review_attempts = 2;
    e.d.store().save_settings(&settings).unwrap();
    let t = approve_task(&e, "Limite").await;
    wait_until("bloqueio de review", || {
        task(&e.d, &t.id).status == TaskStatus::Blocked
    })
    .await;
    wait_idle(&e.d).await;
    let blocked = task(&e.d, &t.id);
    assert_eq!(
        (blocked.stage, blocked.review_attempts),
        (TaskStage::Review, 2)
    );
    assert!(blocked.error.unwrap().contains("2"));
    assert!(Path::new(blocked.worktree_path.as_ref().unwrap()).exists());
    assert_eq!(
        threads(&e.d, &t.id)
            .iter()
            .filter(|t| t.stage == TaskStage::Implementing)
            .count(),
        2
    );
    assert!(events(&e.d, &t.id)
        .iter()
        .any(|e| e.kind == "review_blocked"));
    let other = create_todo(&e, "Vaga liberada").await;
    wait_awaiting(&e.d, &other.id).await;
    allow.store(true, Ordering::SeqCst);
    let resumed: Task = call(&e.d, m::TASK_RETRY, json!({"id":t.id})).await;
    assert_eq!(
        (resumed.stage, resumed.status, resumed.review_attempts),
        (TaskStage::Implementing, TaskStatus::Queued, 0)
    );
    wait_pr(&e.d, &t.id).await;
    assert_eq!(task(&e.d, &t.id).review_attempts, 1);
    assert_eq!(
        artifacts(&e.d, &t.id)
            .iter()
            .filter(|a| a.kind == "review")
            .count(),
        3
    );
}

#[tokio::test]
async fn malformed_review_errors_without_approving_or_consuming_attempt_and_can_retry() {
    for malformed in [
        "aprovado",
        "<apex-result>{}</apex-result>",
        "<apex-result>not JSON</apex-result>",
        "<apex-result>{\"verdict\":\"approved\",\"summary\":\"\",\"findings\":[]}</apex-result>",
        "<apex-result>{\"verdict\":\"maybe\",\"summary\":\"OK\",\"findings\":[]}</apex-result>",
        "<apex-result>{\"verdict\":\"approved\",\"summary\":\"OK\",\"findings\":[null]}</apex-result>",
        "<apex-result>{\"verdict\":\"changes_requested\",\"summary\":\"Fix\",\"findings\":[]}</apex-result>",
        "<apex-result>{\"verdict\":\"changes_requested\",\"summary\":\"Fix\",\"findings\":[\"  \n \" ]}</apex-result>",
        "<apex-result>{}</apex-result><apex-result>{}</apex-result>",
        "<apex-result>{\"verdict\":\"approved\",\"summary\":\"OK\",\"findings\":[]}</apex-result> mas falta corrigir",
    ] {
        let valid = Arc::new(AtomicBool::new(false));
        let flag = valid.clone();
        let e = env(1, move |s| development_spec(s, if flag.load(Ordering::SeqCst) { APPROVED } else { malformed })).await;
        let t = approve_task(&e, "Veredito inválido").await;
        wait_error(&e.d, &t.id).await;
        let failed = task(&e.d, &t.id);
        assert_eq!((failed.stage, failed.review_attempts), (TaskStage::Review, 0));
        assert!(failed.error.unwrap().contains("review"));
        valid.store(true, Ordering::SeqCst);
        let _: Task = call(&e.d, m::TASK_RETRY, json!({"id":t.id})).await;
        wait_pr(&e.d, &t.id).await;
        assert_eq!(threads(&e.d, &t.id).iter().filter(|t| t.stage == TaskStage::Implementing).count(), 1);
    }
}

#[tokio::test]
async fn development_agent_failures_retry_the_failed_stage_without_repeating_plan() {
    for stage in ["IMPLEMENTAÇÃO", "REVIEW"] {
        let first = Arc::new(AtomicBool::new(true));
        let e = env(1, move |s| {
            if is_stage(&s, stage) && first.swap(false, Ordering::SeqCst) {
                fail_spec(s)
            } else {
                development_spec(s, APPROVED)
            }
        })
        .await;
        let t = approve_task(&e, "Falha na execução").await;
        wait_error(&e.d, &t.id).await;
        let failed = task(&e.d, &t.id);
        assert_eq!(
            failed.stage,
            if stage == "REVIEW" {
                TaskStage::Review
            } else {
                TaskStage::Implementing
            }
        );
        assert_eq!(failed.review_attempts, 0);
        let _: Task = call(&e.d, m::TASK_RETRY, json!({"id":t.id})).await;
        wait_pr(&e.d, &t.id).await;
        assert_eq!(threads(&e.d, &t.id).len(), 5);
        assert_eq!(artifacts(&e.d, &t.id).len(), 5);
    }
}

#[tokio::test]
async fn cancel_during_development_does_not_save_artifact_or_advance_task() {
    for stage in ["IMPLEMENTAÇÃO", "REVIEW"] {
        let e = env(1, move |s| {
            if is_stage(&s, stage) {
                text_spec(s, APPROVED, "sleep 0.4; printf '%s\\n' \"$1\"")
            } else {
                development_spec(s, APPROVED)
            }
        })
        .await;
        let t = approve_task(&e, "Cancelar desenvolvimento").await;
        let expected = if stage == "REVIEW" {
            TaskStage::Review
        } else {
            TaskStage::Implementing
        };
        wait_until("etapa em execução", || {
            threads(&e.d, &t.id)
                .iter()
                .any(|t| t.stage == expected && t.state == ThreadState::Running)
        })
        .await;
        let _: Task = call(&e.d, m::TASK_CANCEL, json!({"id":t.id})).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(is(
            &task(&e.d, &t.id),
            TaskStage::Canceled,
            TaskStatus::Idle
        ));
        let kind = if stage == "REVIEW" {
            "review"
        } else {
            "implementation"
        };
        assert!(artifacts(&e.d, &t.id).iter().all(|a| a.kind != kind));
        assert_eq!(task(&e.d, &t.id).review_attempts, 0);
    }
}

#[tokio::test]
async fn development_uses_stage_config_and_forces_review_read_only_in_same_worktree() {
    let specs = Arc::new(std::sync::Mutex::new(Vec::<CommandSpec>::new()));
    let recorded = specs.clone();
    let e = env(1, move |s| {
        recorded.lock().unwrap().push(s.clone());
        development_spec(s, APPROVED)
    })
    .await;
    let mut settings = e.d.store().settings().unwrap();
    settings.pipeline.stages = serde_json::from_value(json!({
        "implementing":{"model":"global-implementation"},
        "review":{"model":"review-model", "permission_mode":"auto"}
    }))
    .unwrap();
    e.d.store().save_settings(&settings).unwrap();
    let t = create_todo(&e, "Configuração das etapas").await;
    wait_awaiting(&e.d, &t.id).await;
    let _: Task = call(
        &e.d,
        m::TASK_UPDATE,
        json!({"id":t.id,"agent_config":{"implementing":{"model":"task-implementation"}}}),
    )
    .await;
    let _: Task = call(&e.d, m::TASK_APPROVE, json!({"id":t.id})).await;
    wait_pr(&e.d, &t.id).await;
    let recorded = specs.lock().unwrap();
    let implementation = recorded
        .iter()
        .find(|s| is_stage(s, "IMPLEMENTAÇÃO"))
        .unwrap();
    let review = recorded.iter().find(|s| is_stage(s, "REVIEW")).unwrap();
    let has_option =
        |s: &CommandSpec, flag: &str, value: &str| s.args.windows(2).any(|a| a == [flag, value]);
    assert!(has_option(implementation, "--model", "task-implementation"));
    assert!(has_option(implementation, "--permission-mode", "auto"));
    assert!(has_option(review, "--model", "review-model"));
    assert!(has_option(review, "--permission-mode", "plan"));
    assert_eq!(implementation.cwd, review.cwd);
    assert_eq!(
        std::fs::read_to_string(review.cwd.join("feature.txt")).unwrap(),
        "implementado\n"
    );
    let review_thread = threads(&e.d, &t.id)
        .into_iter()
        .find(|t| t.stage == TaskStage::Review)
        .unwrap();
    let prompt = prompt_of(&e.d, &review_thread.id);
    assert!(prompt.contains("Implementação concluída e testes executados."));
    assert!(prompt.contains("arquivos novos não rastreados"));
}

#[tokio::test]
async fn restart_resumes_development_from_persisted_stage_in_existing_worktree() {
    for stage in [TaskStage::Implementing, TaskStage::Review] {
        let repo = repo();
        let data = tempfile::tempdir().unwrap();
        let db = data.path().join("apex.db");
        let wt = data.path().join("worktree");
        apex_git::add_worktree(repo.path(), &wt, "apex/task-1-restart", true, Some("main"))
            .unwrap();
        let id = {
            let s = Store::open(&db).unwrap();
            let p = s.add_project(repo.path().to_str().unwrap(), None).unwrap();
            let t = s
                .create_task(apex_core::NewTask {
                    project_id: p.id,
                    title: "Retomar".into(),
                    description: String::new(),
                    base_branch: "main".into(),
                    priority: apex_protocol::TaskPriority::Medium,
                    stage: TaskStage::Backlog,
                })
                .unwrap();
            s.set_task_worktree(&t.id, "apex/task-1-restart", wt.to_str().unwrap())
                .unwrap();
            s.add_artifact(
                &t.id,
                TaskStage::Research,
                "research",
                "Pesquisa persistida",
                None,
            )
            .unwrap();
            s.add_artifact(&t.id, TaskStage::Planning, "plan", "Plano persistido", None)
                .unwrap();
            if stage == TaskStage::Review {
                std::fs::write(wt.join("feature.txt"), "implementado\n").unwrap();
                s.add_artifact(
                    &t.id,
                    TaskStage::Implementing,
                    "implementation",
                    "Implementação persistida",
                    None,
                )
                .unwrap();
            }
            s.set_task_stage_status(&t.id, stage, TaskStatus::Running, None)
                .unwrap();
            t.id
        };
        let github = support::publication_fixture(repo.path(), data.path());
        let d = Daemon::open(&db)
            .unwrap()
            .with_github(github)
            .with_pipeline_tick(TICK)
            .with_spec_hook(|s| development_spec(s, APPROVED));
        assert!(is(&task(&d, &id), stage, TaskStatus::Queued));
        d.start_pipeline();
        wait_pr(&d, &id).await;
        assert_eq!(task(&d, &id).worktree_path.as_deref(), wt.to_str());
        assert_eq!(
            threads(&d, &id).len(),
            if stage == TaskStage::Review { 1 } else { 2 }
        );
        assert_eq!(task(&d, &id).review_attempts, 1);
    }
}

#[tokio::test]
async fn review_error_after_rejection_preserves_counter_and_retries_only_review() {
    let reviews = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let e = env(1, move |s| {
        if is_stage(&s, "REVIEW") {
            match reviews.fetch_add(1, Ordering::SeqCst) {
                0 => development_spec(s, REJECTED),
                1 => fail_spec(s),
                _ => development_spec(s, APPROVED),
            }
        } else {
            development_spec(s, APPROVED)
        }
    })
    .await;
    let t = approve_task(&e, "Erro após correção").await;
    wait_error(&e.d, &t.id).await;
    let failed = task(&e.d, &t.id);
    assert_eq!(
        (failed.stage, failed.review_attempts),
        (TaskStage::Review, 1)
    );
    let resumed: Task = call(&e.d, m::TASK_RETRY, json!({"id":t.id})).await;
    assert_eq!(
        (resumed.stage, resumed.review_attempts),
        (TaskStage::Review, 1)
    );
    wait_pr(&e.d, &t.id).await;
    assert_eq!(task(&e.d, &t.id).review_attempts, 2);
    assert_eq!(
        threads(&e.d, &t.id)
            .iter()
            .filter(|t| t.stage == TaskStage::Implementing)
            .count(),
        2
    );
}
