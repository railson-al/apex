use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use asaf_agents::{adapter_for, runner, CommandSpec};
use asaf_core::Store;
use asaf_protocol::{
    methods as m, AgentEvent, AgentKind, Notification, Role, RpcError, Settings,
    ThreadEventPayload, ThreadState,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot};

/// thread_id -> (geração do turno, cancelamento)
type RunningTurns = HashMap<String, (u64, oneshot::Sender<()>)>;
type SpecHook = Arc<dyn Fn(CommandSpec) -> CommandSpec + Send + Sync>;

#[derive(Clone)]
pub struct Daemon {
    store: Arc<Store>,
    notify: broadcast::Sender<String>,
    running: Arc<Mutex<RunningTurns>>,
    generation: Arc<AtomicU64>,
    spec_hook: Option<SpecHook>,
    /// Cache da verificação de atualizações (consulta rede).
    updates: Arc<tokio::sync::Mutex<Option<(std::time::Instant, Value)>>>,
    /// Cache de `agent.models` por agente (só respostas sem erro).
    models:
        Arc<tokio::sync::Mutex<std::collections::HashMap<AgentKind, (std::time::Instant, Value)>>>,
    /// Cache de `agent.limits` (a API de uso do Claude limita consultas).
    limits: Arc<tokio::sync::Mutex<Option<(std::time::Instant, Value)>>>,
    /// Agentes com atualização em andamento (uma por vez por agente).
    updating: Arc<Mutex<std::collections::HashSet<AgentKind>>>,
    /// Terminais abertos (PTY) por id.
    terms: crate::term::Terms,
}

/// Validade do cache da lista de modelos das CLIs.
const MODELS_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// Tempo máximo para uma CLI listar seus modelos.
const MODELS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Validade do cache dos limites das assinaturas; `force` respeita o mínimo.
const LIMITS_TTL: std::time::Duration = std::time::Duration::from_secs(2 * 60);
const LIMITS_MIN_TTL: std::time::Duration = std::time::Duration::from_secs(15);

/// Validade do cache de atualizações das CLIs.
const UPDATES_TTL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

pub type RpcResult = Result<Value, RpcError>;

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::new(RpcError::INTERNAL, e.to_string())
}

fn term_err(e: crate::term::TermError) -> RpcError {
    match e {
        crate::term::TermError::NotFound => {
            RpcError::new(RpcError::INVALID_PARAMS, "terminal não encontrado")
        }
        crate::term::TermError::Io(e) => internal(e),
    }
}

fn p<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params)
        .map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn to_value<T: serde::Serialize>(v: T) -> RpcResult {
    serde_json::to_value(v).map_err(internal)
}

#[derive(Deserialize)]
struct IdP {
    id: String,
}
#[derive(Deserialize)]
struct RootP {
    root: String,
}

fn sanitize_branch_dir(branch: &str) -> String {
    branch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

impl Daemon {
    pub fn new(store: Store) -> Self {
        let (notify, _) = broadcast::channel(1024);
        Self {
            store: Arc::new(store),
            notify,
            running: Default::default(),
            generation: Default::default(),
            spec_hook: None,
            updates: Default::default(),
            models: Default::default(),
            limits: Default::default(),
            updating: Default::default(),
            terms: Default::default(),
        }
    }

    pub fn open(db: &Path) -> anyhow::Result<Self> {
        Ok(Self::new(Store::open(db)?))
    }

    /// Permite substituir o comando da CLI (testes / binários customizados).
    pub fn with_spec_hook(
        mut self,
        f: impl Fn(CommandSpec) -> CommandSpec + Send + Sync + 'static,
    ) -> Self {
        self.spec_hook = Some(Arc::new(f));
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.notify.subscribe()
    }

    fn emit(&self, method: &str, params: Value) {
        if let Ok(s) = serde_json::to_string(&Notification::new(method, params)) {
            let _ = self.notify.send(s);
        }
    }

    /// Só permite operar em diretórios que pertencem a um projeto registrado
    /// (raiz do projeto ou uma de suas worktrees).
    fn known_root(&self, root: &str) -> Result<PathBuf, RpcError> {
        let want = Path::new(root)
            .canonicalize()
            .map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, format!("{root}: {e}")))?;
        for proj in self.store.list_projects().map_err(internal)? {
            let pp = Path::new(&proj.path);
            if pp.canonicalize().ok().as_deref() == Some(want.as_path()) {
                return Ok(want);
            }
            if let Ok(wts) = asaf_git::list_worktrees(pp) {
                if wts.iter().any(|w| {
                    Path::new(&w.path).canonicalize().ok().as_deref() == Some(want.as_path())
                }) {
                    return Ok(want);
                }
            }
        }
        Err(RpcError::new(
            RpcError::INVALID_PARAMS,
            format!("diretório não pertence a um projeto: {root}"),
        ))
    }

    /// Ponto de entrada. Todo trabalho bloqueante (git/gh, SQLite, fs) roda no
    /// pool de `spawn_blocking`, para não travar as threads do runtime async
    /// (que também entregam as notificações de streaming).
    pub async fn handle(&self, method: &str, params: Value) -> RpcResult {
        if method == m::AGENT_STATUS {
            return self.agent_status().await;
        }
        if method == m::AGENT_UPDATE_RUN {
            #[derive(Deserialize)]
            struct P {
                agent: AgentKind,
            }
            let a: P = p(params)?;
            return self.start_update(a.agent);
        }
        if method == m::AGENT_MODELS {
            #[derive(Deserialize)]
            struct P {
                agent: AgentKind,
                #[serde(default)]
                force: bool,
            }
            let a: P = p(params)?;
            return self.agent_models(a.agent, a.force).await;
        }
        if method == m::AGENT_LIMITS {
            #[derive(Deserialize, Default)]
            struct P {
                #[serde(default)]
                force: bool,
            }
            let a: P = if params.is_null() {
                P::default()
            } else {
                p(params)?
            };
            return self.agent_limits(a.force).await;
        }
        if method == m::AGENT_USAGE_HISTORY {
            #[derive(Deserialize)]
            struct P {
                agent: AgentKind,
            }
            let a: P = p(params)?;
            let h = tokio::task::spawn_blocking(move || asaf_agents::limits::history(a.agent))
                .await
                .map_err(internal)?;
            return to_value(h);
        }
        if method == m::AGENT_UPDATES {
            #[derive(Deserialize, Default)]
            struct P {
                #[serde(default)]
                force: bool,
            }
            let a: P = if params.is_null() {
                P::default()
            } else {
                p(params)?
            };
            return self.agent_updates(a.force).await;
        }
        let me = self.clone();
        let method = method.to_string();
        tokio::task::spawn_blocking(move || me.handle_sync(&method, params))
            .await
            .map_err(internal)?
    }

    /// Versão instalada × última no npm, para cada CLI. Resultado em cache por
    /// `UPDATES_TTL`; o lock serializa chamadas concorrentes (uma consulta só).
    async fn agent_models(&self, agent: AgentKind, force: bool) -> RpcResult {
        if !force {
            if let Some((at, v)) = self.models.lock().await.get(&agent) {
                if at.elapsed() < MODELS_TTL {
                    return Ok(v.clone());
                }
            }
        }
        let binary = asaf_agents::adapter_for(agent).binary();
        let r = asaf_agents::models::list(agent, binary, MODELS_TIMEOUT).await;
        let ok = r.error.is_none();
        let v = to_value(r)?;
        // Erros não entram no cache: a CLI pode ser instalada/logada a qualquer momento.
        if ok {
            self.models
                .lock()
                .await
                .insert(agent, (std::time::Instant::now(), v.clone()));
        }
        Ok(v)
    }

    /// Limites de 5h/semanal das assinaturas, em paralelo, com cache curto.
    async fn agent_limits(&self, force: bool) -> RpcResult {
        let mut cache = self.limits.lock().await;
        if let Some((at, v)) = cache.as_ref() {
            let ttl = if force { LIMITS_MIN_TTL } else { LIMITS_TTL };
            if at.elapsed() < ttl {
                return Ok(v.clone());
            }
        }
        let tasks: Vec<_> = asaf_agents::limits::SUPPORTED
            .into_iter()
            .map(|k| tokio::task::spawn_blocking(move || asaf_agents::limits::fetch(k)))
            .collect();
        let prev: Vec<asaf_protocol::AgentLimits> = cache
            .as_ref()
            .and_then(|(_, v)| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let now = asaf_agents::limits::now();
        let mut out = vec![];
        for t in tasks {
            let mut l = t.await.map_err(internal)?;
            // falha passageira (token vencido, 429, rede): mantém os últimos dados
            if let Some(p) = prev.iter().find(|p| p.agent == l.agent) {
                asaf_agents::limits::carry_over(p, &mut l, now);
            }
            out.push(l);
        }
        let v = to_value(out)?;
        // 1ª consulta: aquece em segundo plano o cache do histórico (lê GBs de log)
        if cache.is_none() {
            for k in asaf_agents::limits::SUPPORTED {
                tokio::task::spawn_blocking(move || asaf_agents::limits::history(k));
            }
        }
        *cache = Some((std::time::Instant::now(), v.clone()));
        Ok(v)
    }

    async fn agent_updates(&self, force: bool) -> RpcResult {
        let mut cache = self.updates.lock().await;
        if let Some((at, v)) = cache.as_ref() {
            if !force && at.elapsed() < UPDATES_TTL {
                return Ok(v.clone());
            }
        }
        // uma tarefa por CLI, em paralelo: `--version` + consulta à fonte do canal
        let tasks: Vec<_> = AgentKind::ALL
            .into_iter()
            .map(|k| {
                tokio::spawn(async move {
                    let st = asaf_agents::status::detect(k, Default::default()).await;
                    tokio::task::spawn_blocking(move || {
                        let bin = st.binary_path.map(std::path::PathBuf::from);
                        asaf_agents::updates::check(k, bin.as_deref(), st.version.as_deref())
                    })
                    .await
                })
            })
            .collect();
        let mut out = vec![];
        for t in tasks {
            out.push(t.await.map_err(internal)?.map_err(internal)?);
        }
        let v = to_value(out)?;
        *cache = Some((std::time::Instant::now(), v.clone()));
        Ok(v)
    }

    /// Dispara a atualização em segundo plano e responde na hora; o progresso
    /// chega por `EV_AGENT_UPDATE` (uma atualização pode levar minutos).
    fn start_update(&self, agent: AgentKind) -> RpcResult {
        if !self
            .updating
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(agent)
        {
            return Err(RpcError::new(
                RpcError::INVALID_PARAMS,
                "atualização já em andamento",
            ));
        }
        let me = self.clone();
        tokio::spawn(async move {
            me.emit(
                m::EV_AGENT_UPDATE,
                json!({"agent": agent, "state": "running"}),
            );
            let (ok, output) = me.run_update(agent).await;
            // versão nova: invalida o cache e reconsulta só este agente
            *me.updates.lock().await = None;
            let st = asaf_agents::status::detect(agent, Default::default()).await;
            let update = tokio::task::spawn_blocking(move || {
                let bin = st.binary_path.map(PathBuf::from);
                asaf_agents::updates::check(agent, bin.as_deref(), st.version.as_deref())
            })
            .await
            .ok();
            me.updating
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&agent);
            me.emit(
                m::EV_AGENT_UPDATE,
                json!({"agent": agent, "state": if ok { "done" } else { "error" }, "output": output, "update": update}),
            );
        });
        Ok(json!({"started": true}))
    }

    async fn run_update(&self, agent: AgentKind) -> (bool, String) {
        let st = asaf_agents::status::detect(agent, Default::default()).await;
        let Some(bin) = st.binary_path.map(PathBuf::from) else {
            return (false, "CLI não instalada".into());
        };
        let version = st.version.clone();
        let plan = tokio::task::spawn_blocking(move || {
            asaf_agents::updates::plan_update(agent, &bin, version.as_deref())
        })
        .await;
        match plan {
            Ok(Ok(plan)) => {
                asaf_agents::updates::run_update(&plan, asaf_agents::updates::UPDATE_TIMEOUT).await
            }
            Ok(Err(e)) => (false, e),
            Err(e) => (false, e.to_string()),
        }
    }

    async fn agent_status(&self) -> RpcResult {
        let store = self.store.clone();
        let usage = tokio::task::spawn_blocking(move || {
            AgentKind::ALL
                .iter()
                .map(|k| store.usage(*k))
                .collect::<Result<Vec<_>, _>>()
        })
        .await
        .map_err(internal)?
        .map_err(internal)?;
        let mut out = vec![];
        for (k, u) in AgentKind::ALL.into_iter().zip(usage) {
            out.push(asaf_agents::status::detect(k, u).await);
        }
        to_value(out)
    }

    /// Handlers síncronos — chamados sempre a partir de `spawn_blocking`.
    fn handle_sync(&self, method: &str, params: Value) -> RpcResult {
        let s = &self.store;
        match method {
            m::PING => Ok(json!({"pong": true, "protocol": asaf_protocol::PROTOCOL_VERSION})),

            m::PROJECT_LIST => to_value(s.list_projects().map_err(internal)?),
            m::PROJECT_ADD => {
                #[derive(Deserialize)]
                struct P {
                    path: String,
                    name: Option<String>,
                    #[serde(flatten)]
                    meta: asaf_protocol::ProjectMeta,
                }
                let a: P = p(params)?;
                let path = Path::new(&a.path)
                    .canonicalize()
                    .map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))?;
                asaf_git::list_worktrees(&path).map_err(|_| {
                    RpcError::new(RpcError::INVALID_PARAMS, "não é um repositório git")
                })?;
                to_value(
                    s.add_project_with(&path.to_string_lossy(), a.name.as_deref(), a.meta)
                        .map_err(internal)?,
                )
            }
            m::PROJECT_REMOVE => {
                let a: IdP = p(params)?;
                s.remove_project(&a.id).map_err(internal)?;
                Ok(Value::Null)
            }

            m::WORKTREE_LIST => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                }
                let a: P = p(params)?;
                let proj = s.get_project(&a.project_id).map_err(internal)?;
                to_value(asaf_git::list_worktrees(Path::new(&proj.path)).map_err(internal)?)
            }
            m::WORKTREE_ADD => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    branch: String,
                    #[serde(default = "yes")]
                    new_branch: bool,
                    base: Option<String>,
                    path: Option<String>,
                }
                fn yes() -> bool {
                    true
                }
                let a: P = p(params)?;
                let proj = s.get_project(&a.project_id).map_err(internal)?;
                let repo = PathBuf::from(&proj.path);
                let target = match a.path {
                    Some(x) if Path::new(&x).is_absolute() => PathBuf::from(x),
                    Some(_) => {
                        return Err(RpcError::new(
                            RpcError::INVALID_PARAMS,
                            "path da worktree deve ser absoluto",
                        ))
                    }
                    None => {
                        let root = PathBuf::from(s.settings().map_err(internal)?.worktree_root);
                        let root = if root.is_absolute() {
                            root
                        } else {
                            repo.join(root)
                        };
                        root.join(format!("{}-{}", proj.name, sanitize_branch_dir(&a.branch)))
                    }
                };
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(internal)?;
                }
                asaf_git::add_worktree(&repo, &target, &a.branch, a.new_branch, a.base.as_deref())
                    .map_err(internal)?;
                to_value(asaf_git::list_worktrees(&repo).map_err(internal)?)
            }
            m::WORKTREE_REMOVE => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    path: String,
                    #[serde(default)]
                    force: bool,
                }
                let a: P = p(params)?;
                let proj = s.get_project(&a.project_id).map_err(internal)?;
                let repo = Path::new(&proj.path);
                let wts = asaf_git::list_worktrees(repo).map_err(internal)?;
                match wts.iter().find(|w| w.path == a.path) {
                    Some(w) if w.is_main => {
                        return Err(RpcError::new(
                            RpcError::INVALID_PARAMS,
                            "não é possível remover a worktree principal",
                        ))
                    }
                    None => {
                        return Err(RpcError::new(
                            RpcError::INVALID_PARAMS,
                            "worktree desconhecida",
                        ))
                    }
                    _ => {}
                }
                asaf_git::remove_worktree(repo, Path::new(&a.path), a.force).map_err(internal)?;
                to_value(asaf_git::list_worktrees(repo).map_err(internal)?)
            }

            m::THREAD_LIST => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    worktree_path: Option<String>,
                }
                let a: P = p(params)?;
                to_value(
                    s.list_threads(&a.project_id, a.worktree_path.as_deref())
                        .map_err(internal)?,
                )
            }
            m::THREAD_CREATE => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    worktree_path: String,
                    agent: Option<AgentKind>,
                    title: Option<String>,
                }
                let a: P = p(params)?;
                self.known_root(&a.worktree_path)?;
                let agent = match a.agent {
                    Some(k) => k,
                    None => match s
                        .get_project(&a.project_id)
                        .map_err(internal)?
                        .default_agent
                    {
                        Some(k) => k,
                        None => s.settings().map_err(internal)?.default_agent,
                    },
                };
                to_value(
                    s.create_thread(&a.project_id, &a.worktree_path, agent, a.title.as_deref())
                        .map_err(internal)?,
                )
            }
            m::THREAD_DELETE => {
                let a: IdP = p(params)?;
                self.cancel(&a.id);
                s.delete_thread(&a.id).map_err(internal)?;
                Ok(Value::Null)
            }
            m::THREAD_MESSAGES => {
                let a: IdP = p(params)?;
                to_value(s.messages(&a.id).map_err(internal)?)
            }
            m::THREAD_SEND => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    text: String,
                    #[serde(default)]
                    options: asaf_protocol::RunOptions,
                }
                let a: P = p(params)?;
                if a.text.trim().is_empty() {
                    return Err(RpcError::new(RpcError::INVALID_PARAMS, "mensagem vazia"));
                }
                let msg = self.start_turn(&a.id, &a.text, &a.options)?;
                to_value(msg)
            }
            m::THREAD_CANCEL => {
                let a: IdP = p(params)?;
                Ok(json!({"cancelled": self.cancel(&a.id)}))
            }

            m::GIT_STATUS => {
                let a: RootP = p(params)?;
                to_value(asaf_git::status(&self.known_root(&a.root)?).map_err(internal)?)
            }
            m::GIT_DIFF => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    file: Option<String>,
                    /// `true`: só o staged; `false`: só o não staged; ausente: tudo vs HEAD.
                    staged: Option<bool>,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                to_value(
                    match a.staged {
                        Some(st) => asaf_git::diff_scoped(&root, a.file.as_deref(), st),
                        None => asaf_git::diff(&root, a.file.as_deref()),
                    }
                    .map_err(internal)?,
                )
            }
            m::GIT_LOG => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    limit: Option<usize>,
                }
                let a: P = p(params)?;
                to_value(
                    asaf_git::log(&self.known_root(&a.root)?, a.limit.unwrap_or(50))
                        .map_err(internal)?,
                )
            }
            m::GIT_PRS => {
                let a: RootP = p(params)?;
                to_value(asaf_git::pull_requests(&self.known_root(&a.root)?).map_err(internal)?)
            }
            m::GIT_STAGE | m::GIT_UNSTAGE => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    paths: Option<Vec<String>>,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                if method == m::GIT_STAGE {
                    asaf_git::stage(&root, a.paths.as_deref())
                } else {
                    asaf_git::unstage(&root, a.paths.as_deref())
                }
                .map_err(internal)?;
                to_value(asaf_git::status(&root).map_err(internal)?)
            }
            m::GIT_DISCARD => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    paths: Vec<String>,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                asaf_git::discard(&root, &a.paths).map_err(internal)?;
                to_value(asaf_git::status(&root).map_err(internal)?)
            }
            m::GIT_COMMIT => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    message: String,
                    #[serde(default)]
                    all: bool,
                    #[serde(default)]
                    amend: bool,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                asaf_git::commit(&root, &a.message, a.all, a.amend).map_err(internal)?;
                to_value(asaf_git::status(&root).map_err(internal)?)
            }
            m::GIT_FETCH | m::GIT_PULL | m::GIT_PUSH => {
                let a: RootP = p(params)?;
                let root = self.known_root(&a.root)?;
                match method {
                    m::GIT_FETCH => asaf_git::fetch(&root),
                    m::GIT_PULL => asaf_git::pull(&root),
                    _ => asaf_git::push(&root),
                }
                .map_err(internal)?;
                to_value(asaf_git::status(&root).map_err(internal)?)
            }

            m::TERM_OPEN => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    cols: Option<u16>,
                    rows: Option<u16>,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                let notify = self.notify.clone();
                let id = crate::term::open(
                    &self.terms,
                    &root,
                    a.cols.unwrap_or(80),
                    a.rows.unwrap_or(24),
                    move |method, params| {
                        if let Ok(s) = serde_json::to_string(&Notification::new(method, params)) {
                            let _ = notify.send(s);
                        }
                    },
                )
                .map_err(internal)?;
                Ok(json!({ "id": id }))
            }
            m::TERM_WRITE => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    data: String,
                }
                let a: P = p(params)?;
                crate::term::write(&self.terms, &a.id, a.data.as_bytes()).map_err(term_err)?;
                Ok(Value::Null)
            }
            m::TERM_RESIZE => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    cols: u16,
                    rows: u16,
                }
                let a: P = p(params)?;
                crate::term::resize(&self.terms, &a.id, a.cols, a.rows).map_err(term_err)?;
                Ok(Value::Null)
            }
            m::TERM_CLOSE => {
                let a: IdP = p(params)?;
                crate::term::close(&self.terms, &a.id);
                Ok(Value::Null)
            }
            m::FS_TREE => {
                let a: RootP = p(params)?;
                to_value(asaf_git::file_tree(&self.known_root(&a.root)?).map_err(internal)?)
            }
            m::FS_READ => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    path: String,
                }
                let a: P = p(params)?;
                to_value(
                    asaf_git::read_file(&self.known_root(&a.root)?, &a.path).map_err(internal)?,
                )
            }
            m::FS_WRITE => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    path: String,
                    content: String,
                }
                let a: P = p(params)?;
                asaf_git::write_file(&self.known_root(&a.root)?, &a.path, &a.content)
                    .map_err(internal)?;
                Ok(Value::Null)
            }

            m::SETTINGS_GET => to_value(s.settings().map_err(internal)?),
            m::SETTINGS_SET => {
                let st: Settings = p(params)?;
                s.save_settings(&st).map_err(internal)?;
                to_value(st)
            }

            other => Err(RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("método desconhecido: {other}"),
            )),
        }
    }

    fn cancel(&self, thread_id: &str) -> bool {
        let tx = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(thread_id);
        tx.map(|(_, t)| t.send(()).is_ok()).unwrap_or(false)
    }

    /// Libera o slot se ainda pertence ao turno `gen`. Retorna `true` se este
    /// turno ainda era o dono (ou se já tinha sido cancelado e nenhum outro entrou).
    fn release(&self, id: &str, gen: u64) -> bool {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        match running.get(id) {
            Some((g, _)) if *g == gen => {
                running.remove(id);
                true
            }
            Some(_) => false,
            None => true,
        }
    }

    fn set_state(&self, id: &str, st: ThreadState) {
        let _ = self.store.set_thread_state(id, st);
        self.emit(m::EV_THREAD_STATE, json!({"thread_id": id, "state": st}));
    }

    fn start_turn(
        &self,
        id: &str,
        text: &str,
        opts: &asaf_protocol::RunOptions,
    ) -> Result<asaf_protocol::Message, RpcError> {
        let s = &self.store;
        let thread = s.get_thread(id).map_err(internal)?;
        // Reserva o slot atomicamente (check + insert sob o mesmo lock).
        // `gen` identifica este turno para que um turno antigo não limpe o novo.
        let gen = self.generation.fetch_add(1, Ordering::Relaxed);
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if running.contains_key(id) {
                return Err(RpcError::new(
                    RpcError::INVALID_PARAMS,
                    "thread já está executando",
                ));
            }
            running.insert(id.to_string(), (gen, cancel_tx));
        }
        let user_msg = match s.add_message(id, Role::User, text) {
            Ok(m) => m,
            Err(e) => {
                self.release(id, gen);
                return Err(internal(e));
            }
        };
        if thread.title == "Nova thread" {
            let t: String = text
                .lines()
                .next()
                .unwrap_or(text)
                .chars()
                .take(60)
                .collect();
            let _ = s.set_thread_title(id, &t);
        }

        let adapter = adapter_for(thread.agent);
        let mut spec = adapter.command(
            text,
            thread.agent_session_id.as_deref(),
            PathBuf::from(&thread.worktree_path),
        );
        adapter.apply_options(&mut spec, opts);
        if let Some(h) = &self.spec_hook {
            spec = h(spec);
        }
        let handle = runner::spawn(adapter, spec);
        let proc_cancel = handle.cancel;
        tokio::spawn(async move {
            if cancel_rx.await.is_ok() {
                let _ = proc_cancel.send(());
            }
        });
        self.set_state(id, ThreadState::Running);

        let me = self.clone();
        let tid = id.to_string();
        let agent = thread.agent;
        let had_session = thread.agent_session_id.is_some();
        let mut events = handle.events;
        tokio::spawn(async move {
            let mut buf = String::new();
            let mut failed = false;
            let mut session_set = had_session;
            let flush = |buf: &mut String, me: &Daemon| {
                if !buf.trim().is_empty() {
                    let _ = me.store.add_message(&tid, Role::Assistant, buf.trim());
                }
                buf.clear();
            };
            while let Some(ev) = events.recv().await {
                match &ev {
                    AgentEvent::SessionStarted { session_id } => {
                        if !session_set && !session_id.is_empty() {
                            let _ = me.store.set_thread_session(&tid, session_id);
                            session_set = true;
                        }
                        continue; // não é interessante para a UI repetidamente
                    }
                    AgentEvent::Text { text } => {
                        if !buf.is_empty() && !buf.ends_with('\n') {
                            buf.push('\n');
                        }
                        buf.push_str(text);
                    }
                    AgentEvent::ToolUse { name, input } => {
                        flush(&mut buf, &me);
                        let _ = me
                            .store
                            .add_message(&tid, Role::Tool, &format!("{name}: {input}"));
                    }
                    AgentEvent::ToolResult { .. } => {}
                    AgentEvent::Usage {
                        input_tokens,
                        output_tokens,
                        cost_usd,
                    } => {
                        let _ = me.store.record_usage(
                            agent,
                            *input_tokens,
                            *output_tokens,
                            cost_usd.unwrap_or(0.0),
                        );
                    }
                    AgentEvent::Error { message } => {
                        failed = true;
                        flush(&mut buf, &me);
                        let _ =
                            me.store
                                .add_message(&tid, Role::System, &format!("Erro: {message}"));
                    }
                    AgentEvent::Done => flush(&mut buf, &me),
                }
                let payload = ThreadEventPayload {
                    thread_id: tid.clone(),
                    event: ev,
                };
                me.emit(
                    m::EV_THREAD_EVENT,
                    serde_json::to_value(payload).unwrap_or_default(),
                );
            }
            // Se outro turno já ocupou o slot (cancelar + reenviar), não mexe no estado dele.
            if me.release(&tid, gen) {
                me.set_state(
                    &tid,
                    if failed {
                        ThreadState::Error
                    } else {
                        ThreadState::Idle
                    },
                );
            }
        });
        Ok(user_msg)
    }
}
