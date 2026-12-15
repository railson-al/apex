use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use apex_agents::{adapter_for, runner, CommandSpec};
use apex_core::{NewTask, Store, TaskPatch};
use apex_protocol::{
    methods as m, AgentEvent, AgentKind, Notification, Role, RpcError, Settings, Task,
    TaskAttachment, TaskPriority, TaskStage, ThreadEventPayload, ThreadState,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot};

use crate::pipeline::{self, Pipeline};

/// thread_id -> (geração do turno, cancelamento)
type RunningTurns = HashMap<String, (u64, oneshot::Sender<()>)>;
type SpecHook = Arc<dyn Fn(CommandSpec) -> CommandSpec + Send + Sync>;

/// Desfecho de um turno, enviado depois de liberar o slot e gravar o estado da thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcome {
    /// O agente reportou erro (ou o processo não pôde ser iniciado).
    pub failed: bool,
    /// Todo o texto do assistente no turno, na ordem em que chegou (sem espaços nas bordas).
    pub text: String,
}

#[derive(Clone)]
pub struct Daemon {
    pub(crate) github: apex_git::github::Github,
    store: Arc<Store>,
    notify: broadcast::Sender<String>,
    running: Arc<Mutex<RunningTurns>>,
    generation: Arc<AtomicU64>,
    spec_hook: Option<SpecHook>,
    /// Scheduler e workers da pipeline de tasks (estado compartilhado).
    pub(crate) pipeline: Arc<Pipeline>,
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
    /// Raiz dos anexos de tasks: `<attachments_dir>/<task_id>/`.
    attachments_dir: PathBuf,
}

/// Tamanho máximo de um anexo de task.
pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;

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

pub(crate) fn internal(e: impl std::fmt::Display) -> RpcError {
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

pub(crate) fn invalid(msg: impl Into<String>) -> RpcError {
    RpcError::new(RpcError::INVALID_PARAMS, msg)
}

/// Erros de domínio (inválido/não encontrado) viram `INVALID_PARAMS`; o resto, `INTERNAL`.
pub(crate) fn core_err(e: apex_core::CoreError) -> RpcError {
    if matches!(e, apex_core::CoreError::Db(_)) {
        internal(e)
    } else {
        invalid(e.to_string())
    }
}

/// Valida uma branch (sem espaços nem flags) e devolve-a sem espaços nas bordas.
fn check_branch(b: &str) -> Result<String, RpcError> {
    let b = b.trim();
    apex_git::validate_ref(b).map_err(|e| invalid(e.to_string()))?;
    Ok(b.to_string())
}

/// Campo opcional de texto: vazio ou só espaços vira `None`.
fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `Some(None)` quando o campo vem como `null` (limpar), `None` quando está ausente.
fn double_option<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<Value>>, D::Error> {
    Option::<Value>::deserialize(d).map(Some)
}

/// Tipo MIME pela extensão (o daemon não inspeciona o conteúdo).
fn mime_for(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "txt" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Remove um arquivo; ausente é normal, outros erros só são registrados.
fn remove_quiet(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), "falha ao remover anexo: {e}");
        }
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

pub(crate) fn sanitize_branch_dir(branch: &str) -> String {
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
            github: apex_git::github::Github::default(),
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
            attachments_dir: apex_platform::data_dir().join("attachments"),
            pipeline: Arc::new(Pipeline::new(pipeline::DEFAULT_TICK)),
        }
    }

    /// Abre o banco; anexos ficam em `attachments/` ao lado dele.
    pub fn open(db: &Path) -> anyhow::Result<Self> {
        let dir = db.parent().unwrap_or(Path::new(".")).join("attachments");
        Ok(Self::new(Store::open(db)?).with_attachments_dir(dir))
    }

    /// Diretório raiz dos anexos (testes usam um temporário).
    pub fn with_attachments_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.attachments_dir = dir.into();
        self
    }

    /// Armazenamento (SQLite). Usado por testes e pelas rotinas internas do daemon.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// CLI de GitHub usada para detalhes/reviews (aceita wrappers locais).
    pub fn with_github(mut self, github: apex_git::github::Github) -> Self {
        self.github = github;
        self
    }

    /// Intervalo do tick de segurança do scheduler (testes usam valores curtos).
    pub fn with_pipeline_tick(mut self, tick: std::time::Duration) -> Self {
        let mut pipeline = Pipeline::new(tick);
        pipeline.stage_timeout = self.pipeline.stage_timeout;
        self.pipeline = Arc::new(pipeline);
        self
    }

    /// Tempo máximo de uma etapa com agente (testes usam valores curtos).
    pub fn with_stage_timeout(mut self, limit: std::time::Duration) -> Self {
        let mut pipeline = Pipeline::new(self.pipeline.tick);
        pipeline.stage_timeout = limit;
        self.pipeline = Arc::new(pipeline);
        self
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

    pub(crate) fn emit(&self, method: &str, params: Value) {
        if let Ok(s) = serde_json::to_string(&Notification::new(method, params)) {
            let _ = self.notify.send(s);
        }
    }

    pub(crate) fn emit_task(&self, task: &Task) {
        self.emit(m::EV_TASK_UPDATED, json!({ "task": task }));
    }

    /// Pasta dos anexos de uma task; rejeita ids com separadores de caminho.
    fn task_attachments_dir(&self, task_id: &str) -> Result<PathBuf, RpcError> {
        if task_id.is_empty()
            || !task_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(invalid("id de task inválido"));
        }
        Ok(self.attachments_dir.join(task_id))
    }

    /// Copia `src` para a pasta da task e registra o anexo.
    fn attach_file(&self, task_id: &str, src: &Path) -> Result<TaskAttachment, RpcError> {
        if !src.is_absolute() {
            return Err(invalid("source_path deve ser absoluto"));
        }
        let meta =
            std::fs::metadata(src).map_err(|e| invalid(format!("{}: {e}", src.display())))?;
        if !meta.is_file() {
            return Err(invalid(format!(
                "não é um arquivo regular: {}",
                src.display()
            )));
        }
        if meta.len() > MAX_ATTACHMENT_BYTES {
            return Err(invalid("arquivo maior que 25 MiB"));
        }
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| invalid("nome de arquivo inválido"))?;
        let id = apex_core::new_id();
        let dir = self.task_attachments_dir(task_id)?;
        std::fs::create_dir_all(&dir).map_err(internal)?;
        let dest = dir.join(format!("{id}-{name}"));
        let size = std::fs::copy(src, &dest).map_err(internal)?;
        if size > MAX_ATTACHMENT_BYTES {
            remove_quiet(&dest);
            return Err(invalid("arquivo maior que 25 MiB"));
        }
        let att = TaskAttachment {
            id,
            task_id: task_id.to_string(),
            mime: mime_for(&name).to_string(),
            name,
            size,
            path: dest.to_string_lossy().into_owned(),
            created_at: apex_core::now_ms(),
        };
        if let Err(e) = self.store.add_attachment(&att) {
            remove_quiet(&dest);
            return Err(core_err(e));
        }
        Ok(att)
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
            if let Ok(wts) = apex_git::list_worktrees(pp) {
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
            let h = tokio::task::spawn_blocking(move || apex_agents::limits::history(a.agent))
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
        let binary = apex_agents::adapter_for(agent).binary();
        let r = apex_agents::models::list(agent, binary, MODELS_TIMEOUT).await;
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
        let tasks: Vec<_> = apex_agents::limits::SUPPORTED
            .into_iter()
            .map(|k| tokio::task::spawn_blocking(move || apex_agents::limits::fetch(k)))
            .collect();
        let prev: Vec<apex_protocol::AgentLimits> = cache
            .as_ref()
            .and_then(|(_, v)| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let now = apex_agents::limits::now();
        let mut out = vec![];
        for t in tasks {
            let mut l = t.await.map_err(internal)?;
            // falha passageira (token vencido, 429, rede): mantém os últimos dados
            if let Some(p) = prev.iter().find(|p| p.agent == l.agent) {
                apex_agents::limits::carry_over(p, &mut l, now);
            }
            out.push(l);
        }
        let v = to_value(out)?;
        // 1ª consulta: aquece em segundo plano o cache do histórico (lê GBs de log)
        if cache.is_none() {
            for k in apex_agents::limits::SUPPORTED {
                tokio::task::spawn_blocking(move || apex_agents::limits::history(k));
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
                    let st = apex_agents::status::detect(k, Default::default()).await;
                    tokio::task::spawn_blocking(move || {
                        let bin = st.binary_path.map(std::path::PathBuf::from);
                        apex_agents::updates::check(k, bin.as_deref(), st.version.as_deref())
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
            let st = apex_agents::status::detect(agent, Default::default()).await;
            let update = tokio::task::spawn_blocking(move || {
                let bin = st.binary_path.map(PathBuf::from);
                apex_agents::updates::check(agent, bin.as_deref(), st.version.as_deref())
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
        let st = apex_agents::status::detect(agent, Default::default()).await;
        let Some(bin) = st.binary_path.map(PathBuf::from) else {
            return (false, "CLI não instalada".into());
        };
        let version = st.version.clone();
        let plan = tokio::task::spawn_blocking(move || {
            apex_agents::updates::plan_update(agent, &bin, version.as_deref())
        })
        .await;
        match plan {
            Ok(Ok(plan)) => {
                apex_agents::updates::run_update(&plan, apex_agents::updates::UPDATE_TIMEOUT).await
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
            out.push(apex_agents::status::detect(k, u).await);
        }
        to_value(out)
    }

    /// Handlers síncronos — chamados sempre a partir de `spawn_blocking`.
    fn handle_sync(&self, method: &str, params: Value) -> RpcResult {
        let s = &self.store;
        match method {
            m::PING => Ok(json!({"pong": true, "protocol": apex_protocol::PROTOCOL_VERSION})),

            m::PROJECT_LIST => to_value(s.list_projects().map_err(internal)?),
            m::PROJECT_UPDATE_META => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    pipeline_config: Value,
                }
                let a: P = p(params)?;
                let config =
                    if a.pipeline_config.is_null() {
                        None
                    } else {
                        Some(serde_json::from_value(a.pipeline_config).map_err(|e| {
                            invalid(format!("configuração de pipeline inválida: {e}"))
                        })?)
                    };
                let project = s.set_project_pipeline(&a.id, config).map_err(core_err)?;
                self.emit(m::EV_PROJECT_UPDATED, json!({"project":project}));
                self.wake_scheduler();
                to_value(project)
            }
            m::PIPELINE_RESOLVE => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    project_config: Option<apex_protocol::StageConfigs>,
                    #[serde(default)]
                    task_config: apex_protocol::StageConfigs,
                }
                let a: P = p(params)?;
                let project = s.get_project(&a.project_id).map_err(core_err)?;
                let settings = s.settings().map_err(core_err)?;
                let config = a
                    .project_config
                    .or(project.pipeline_config)
                    .unwrap_or_default();
                let resolved: Vec<_> = apex_protocol::PipelineStage::ALL
                    .into_iter()
                    .map(|stage| {
                        apex_protocol::explain_stage(
                            stage,
                            &a.task_config,
                            &config,
                            &settings,
                            project.default_agent,
                        )
                    })
                    .collect();
                to_value(resolved)
            }
            m::PROJECT_ADD => {
                #[derive(Deserialize)]
                struct P {
                    path: String,
                    name: Option<String>,
                    #[serde(flatten)]
                    meta: apex_protocol::ProjectMeta,
                }
                let a: P = p(params)?;
                let path = Path::new(&a.path)
                    .canonicalize()
                    .map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))?;
                apex_git::list_worktrees(&path).map_err(|_| {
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
                to_value(apex_git::list_worktrees(Path::new(&proj.path)).map_err(internal)?)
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
                        let root = pipeline::worktree_root(
                            &repo,
                            &s.settings().map_err(internal)?.worktree_root,
                        );
                        root.join(format!("{}-{}", proj.name, sanitize_branch_dir(&a.branch)))
                    }
                };
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(internal)?;
                }
                apex_git::add_worktree(&repo, &target, &a.branch, a.new_branch, a.base.as_deref())
                    .map_err(internal)?;
                to_value(apex_git::list_worktrees(&repo).map_err(internal)?)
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
                let wts = apex_git::list_worktrees(repo).map_err(internal)?;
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
                apex_git::remove_worktree(repo, Path::new(&a.path), a.force).map_err(
                    |e| match e {
                        apex_git::GitError::Dirty(_) => {
                            RpcError::new(RpcError::WORKTREE_DIRTY, e.to_string())
                        }
                        e => internal(e),
                    },
                )?;
                to_value(apex_git::list_worktrees(repo).map_err(internal)?)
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
                    options: apex_protocol::RunOptions,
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
                to_value(apex_git::status(&self.known_root(&a.root)?).map_err(internal)?)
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
                        Some(st) => apex_git::diff_scoped(&root, a.file.as_deref(), st),
                        None => apex_git::diff(&root, a.file.as_deref()),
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
                    apex_git::log(&self.known_root(&a.root)?, a.limit.unwrap_or(50))
                        .map_err(internal)?,
                )
            }
            m::GIT_PRS => {
                let a: RootP = p(params)?;
                to_value(apex_git::pull_requests(&self.known_root(&a.root)?).map_err(internal)?)
            }
            m::GIT_BRANCHES => {
                let a: RootP = p(params)?;
                to_value(apex_git::branches(&self.known_root(&a.root)?).map_err(internal)?)
            }

            m::TASK_LIST => {
                #[derive(Deserialize, Default)]
                struct P {
                    project_id: Option<String>,
                }
                let a: P = if params.is_null() {
                    P::default()
                } else {
                    p(params)?
                };
                to_value(s.list_tasks(a.project_id.as_deref()).map_err(core_err)?)
            }
            m::TASK_PR => {
                let a: IdP = p(params)?;
                let task = s.get_task(&a.id).map_err(core_err)?;
                let project = s.get_project(&task.project_id).map_err(core_err)?;
                let selector = task
                    .pr_number
                    .map(|n| n.to_string())
                    .or(task.branch.clone())
                    .ok_or_else(|| invalid("PR ainda não publicado para esta task."))?;
                let detail = self
                    .github
                    .detail(Path::new(&project.path), &selector)
                    .map_err(internal)?;
                if task
                    .branch
                    .as_ref()
                    .is_some_and(|branch| branch != &detail.head_ref)
                {
                    return Err(invalid("PR encontrado pertence a outra branch"));
                }
                let updated = s
                    .set_task_pr(&a.id, detail.number, &detail.url, &detail.state)
                    .map_err(core_err)?;
                let updated = s
                    .cache_task_pr_summary(&updated.id, &detail)
                    .map_err(core_err)?;
                self.emit_task(&updated);
                self.emit_pipeline_status();
                to_value(detail)
            }
            m::TASK_PR_REVIEW => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    event: apex_protocol::PrReviewEvent,
                    #[serde(default)]
                    body: String,
                }
                let a: P = p(params)?;
                let task = s.get_task(&a.id).map_err(core_err)?;
                let number = task
                    .pr_number
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| invalid("Abra o PR no app antes de enviar uma revisão."))?;
                if task.pr_state.as_deref() != Some("OPEN") {
                    return Err(invalid("O PR não está aberto para revisão."));
                }
                if a.event == apex_protocol::PrReviewEvent::RequestChanges
                    && a.body.trim().is_empty()
                {
                    return Err(invalid("descreva as alterações solicitadas"));
                }
                let project = s.get_project(&task.project_id).map_err(core_err)?;
                self.github
                    .review(Path::new(&project.path), number, a.event, a.body.trim())
                    .map_err(internal)?;
                s.add_task_event(
                    &a.id,
                    "pr_review_sent",
                    match a.event {
                        apex_protocol::PrReviewEvent::Approve => "Aprovação enviada ao GitHub",
                        apex_protocol::PrReviewEvent::RequestChanges => {
                            "Alterações solicitadas no GitHub"
                        }
                    },
                )
                .map_err(core_err)?;
                self.emit_task(&s.get_task(&a.id).map_err(core_err)?);
                Ok(Value::Null)
            }
            m::TASK_GET => {
                let a: IdP = p(params)?;
                let task = s.get_task(&a.id).map_err(core_err)?;
                let events = s.task_events(&a.id).map_err(core_err)?;
                let artifacts = s.list_artifacts(&a.id).map_err(core_err)?;
                let threads = s.list_task_threads(&a.id).map_err(core_err)?;
                let usage_by_stage = s.task_usage_by_stage(&a.id).map_err(core_err)?;
                Ok(json!({
                    "task": task,
                    "events": events,
                    "artifacts": artifacts,
                    "threads": threads,
                    "usage_by_stage": usage_by_stage,
                }))
            }
            m::TASK_CREATE => {
                #[derive(Deserialize)]
                struct P {
                    project_id: String,
                    title: String,
                    description: Option<String>,
                    base_branch: Option<String>,
                    priority: Option<TaskPriority>,
                    stage: Option<TaskStage>,
                    agent_config: Option<apex_protocol::StageConfigs>,
                }
                let a: P = p(params)?;
                let stage = a.stage.unwrap_or(TaskStage::Backlog);
                if !matches!(stage, TaskStage::Backlog | TaskStage::Todo) {
                    return Err(invalid("a task só pode ser criada em backlog ou todo"));
                }
                let proj = s.get_project(&a.project_id).map_err(core_err)?;
                let base_branch = match non_empty(a.base_branch) {
                    Some(b) => check_branch(&b)?,
                    None => apex_git::current_branch(Path::new(&proj.path))
                        .map_err(internal)?
                        .ok_or_else(|| {
                            invalid("repositório em HEAD destacado: informe base_branch")
                        })?,
                };
                let task = s
                    .create_task_with_config(
                        NewTask {
                            project_id: a.project_id,
                            title: a.title,
                            description: a.description.unwrap_or_default(),
                            base_branch,
                            priority: a.priority.unwrap_or(TaskPriority::Medium),
                            stage,
                        },
                        a.agent_config,
                    )
                    .map_err(core_err)?;
                self.emit_task(&task);
                self.wake_scheduler();
                to_value(task)
            }
            m::TASK_UPDATE => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    title: Option<String>,
                    description: Option<String>,
                    base_branch: Option<String>,
                    priority: Option<TaskPriority>,
                    /// Ausente = não altera; `null` = limpa; valor = define.
                    #[serde(default, deserialize_with = "double_option")]
                    agent_config: Option<Option<Value>>,
                }
                let a: P = p(params)?;
                let patch = TaskPatch {
                    title: a.title,
                    description: a.description,
                    base_branch: match a.base_branch {
                        Some(b) => Some(check_branch(&b)?),
                        None => None,
                    },
                    priority: a.priority,
                    agent_config: a.agent_config,
                };
                let task = s.update_task(&a.id, patch).map_err(core_err)?;
                self.emit_task(&task);
                self.wake_scheduler();
                to_value(task)
            }
            m::TASK_MOVE => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    stage: TaskStage,
                    before_id: Option<String>,
                }
                let a: P = p(params)?;
                to_value(self.task_move(&a.id, a.stage, a.before_id.as_deref())?)
            }
            m::TASK_APPROVE => {
                let a: IdP = p(params)?;
                to_value(self.task_approve(&a.id)?)
            }
            m::TASK_REQUEST_CHANGES => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    feedback: String,
                }
                let a: P = p(params)?;
                to_value(self.task_request_changes(&a.id, &a.feedback)?)
            }
            m::TASK_CANCEL => {
                let a: IdP = p(params)?;
                to_value(self.task_cancel(&a.id)?)
            }
            m::TASK_RETRY => {
                let a: IdP = p(params)?;
                to_value(self.task_retry(&a.id)?)
            }
            m::PIPELINE_STATUS => to_value(self.pipeline_status()),
            m::TASK_DELETE => {
                let a: IdP = p(params)?;
                self.stop_run(&a.id);
                s.delete_task(&a.id).map_err(core_err)?;
                if let Ok(dir) = self.task_attachments_dir(&a.id) {
                    if let Err(e) = std::fs::remove_dir_all(&dir) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(dir = %dir.display(), "falha ao remover anexos: {e}");
                        }
                    }
                }
                self.emit(m::EV_TASK_DELETED, json!({ "id": a.id }));
                Ok(Value::Null)
            }
            m::TASK_ATTACH => {
                #[derive(Deserialize)]
                struct P {
                    task_id: String,
                    source_path: String,
                }
                let a: P = p(params)?;
                s.get_task(&a.task_id).map_err(core_err)?;
                let att = self.attach_file(&a.task_id, Path::new(&a.source_path))?;
                let task = s.get_task(&a.task_id).map_err(core_err)?;
                self.emit_task(&task);
                to_value(att)
            }
            m::TASK_DETACH => {
                // `id` é o id do anexo
                let a: IdP = p(params)?;
                let att = s.delete_attachment(&a.id).map_err(core_err)?;
                remove_quiet(Path::new(&att.path));
                let task = s.get_task(&att.task_id).map_err(core_err)?;
                self.emit_task(&task);
                Ok(Value::Null)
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
                    apex_git::stage(&root, a.paths.as_deref())
                } else {
                    apex_git::unstage(&root, a.paths.as_deref())
                }
                .map_err(internal)?;
                to_value(apex_git::status(&root).map_err(internal)?)
            }
            m::GIT_DISCARD => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    paths: Vec<String>,
                }
                let a: P = p(params)?;
                let root = self.known_root(&a.root)?;
                apex_git::discard(&root, &a.paths).map_err(internal)?;
                to_value(apex_git::status(&root).map_err(internal)?)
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
                apex_git::commit(&root, &a.message, a.all, a.amend).map_err(internal)?;
                to_value(apex_git::status(&root).map_err(internal)?)
            }
            m::GIT_FETCH | m::GIT_PULL | m::GIT_PUSH => {
                let a: RootP = p(params)?;
                let root = self.known_root(&a.root)?;
                match method {
                    m::GIT_FETCH => apex_git::fetch_all(&root),
                    m::GIT_PULL => apex_git::pull(&root),
                    _ => apex_git::push(&root),
                }
                .map_err(internal)?;
                to_value(apex_git::status(&root).map_err(internal)?)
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
                to_value(apex_git::file_tree(&self.known_root(&a.root)?).map_err(internal)?)
            }
            m::FS_READ => {
                #[derive(Deserialize)]
                struct P {
                    root: String,
                    path: String,
                }
                let a: P = p(params)?;
                to_value(
                    apex_git::read_file(&self.known_root(&a.root)?, &a.path).map_err(internal)?,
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
                apex_git::write_file(&self.known_root(&a.root)?, &a.path, &a.content)
                    .map_err(internal)?;
                Ok(Value::Null)
            }

            m::SETTINGS_GET => to_value(s.settings().map_err(internal)?),
            m::SETTINGS_SET => {
                let st: Settings = p(params)?;
                // valida (ex.: pipeline.max_concurrent >= 1) antes de gravar
                s.save_settings(&st).map_err(core_err)?;
                // novo limite de vagas vale já no próximo ciclo do scheduler
                self.wake_scheduler();
                self.emit_pipeline_status();
                self.emit(m::EV_SETTINGS_UPDATED, json!({"settings":st}));
                to_value(st)
            }

            other => Err(RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("método desconhecido: {other}"),
            )),
        }
    }

    pub(crate) fn cancel(&self, thread_id: &str) -> bool {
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
        opts: &apex_protocol::RunOptions,
    ) -> Result<apex_protocol::Message, RpcError> {
        self.start_turn_with_outcome(id, text, opts)
            .map(|(msg, _)| msg)
    }

    /// Como `thread.send`, e também devolve um receptor que recebe o [`TurnOutcome`]
    /// quando o turno termina. O envio acontece depois de liberar o slot da thread
    /// e gravar o estado final, então quem espera o desfecho já pode enviar outro
    /// turno. Descartar o receptor não afeta o turno.
    pub fn start_turn_with_outcome(
        &self,
        id: &str,
        text: &str,
        opts: &apex_protocol::RunOptions,
    ) -> Result<(apex_protocol::Message, oneshot::Receiver<TurnOutcome>), RpcError> {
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
        let task_id = thread.task_id.clone();
        let had_session = thread.agent_session_id.is_some();
        let mut events = handle.events;
        let (outcome_tx, outcome_rx) = oneshot::channel::<TurnOutcome>();
        tokio::spawn(async move {
            let mut buf = String::new();
            // todo o texto do assistente do turno (para quem espera o desfecho)
            let mut full = String::new();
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
                        if !full.is_empty() && !full.ends_with('\n') {
                            full.push('\n');
                        }
                        full.push_str(text);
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
                        let recorded = me.store.record_thread_usage(
                            &tid,
                            agent,
                            *input_tokens,
                            *output_tokens,
                            *cost_usd,
                        );
                        if let Err(e) = recorded {
                            tracing::warn!("não foi possível registrar consumo: {e}");
                        } else if let Some(task_id) = &task_id {
                            if let Ok(task) = me.store.get_task(task_id) {
                                me.emit_task(&task);
                            }
                        }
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
            // por último: quem espera o desfecho já vê o slot livre e o estado gravado
            let _ = outcome_tx.send(TurnOutcome {
                failed,
                text: full.trim().to_string(),
            });
        });
        Ok((user_msg, outcome_rx))
    }
}
