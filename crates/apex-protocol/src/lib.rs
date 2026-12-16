//! Contrato compartilhado entre o daemon `apexd` e qualquer UI (Tauri, SwiftUI).
//!
//! Transporte: JSON-RPC 2.0, uma mensagem JSON por linha (newline-delimited),
//! via Unix socket (Linux/macOS) ou named pipe (Windows).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Incrementar ao adicionar/alterar métodos: o app recusa daemons de outra versão.
/// 2: metadados de projeto, `agent.updates`, `agent.update_run`.
/// 3: `agent.models`.
/// 6: tasks (`task.*`, `git.branches`) e notificações `task.updated`/`task.deleted`.
/// 7: pipeline de tasks (`Settings.pipeline`, `Project.pipeline_config`, artifacts,
///    `task.get` com `artifacts`/`threads`, constantes `task.approve` etc.).
/// 8: Implementação/Review, artefatos e retomada humana após limite de reviews.
/// 9: detalhes, vínculo e revisão humana de PRs no módulo Tasks.
/// 10: publicação automática, acompanhamento e limpeza de PRs.
/// 11: overrides/preview, consumo por task e resumo de PR nos cards.
/// 12: escrita no git (`git.stage` … `git.push`), refs e pais em `git.log`.
/// 13: modo rápido em `thread.send` (`RunOptions.fast`).
pub const PROTOCOL_VERSION: u32 = 13;

/// Tamanho máximo de uma mensagem (uma linha NDJSON), em bytes, sem o `\n`.
/// Cobre `fs.write` de arquivos até 5 MiB com folga para o escape JSON.
/// Clientes devem recusar localmente mensagens maiores em vez de enviá-las.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Quantos bytes do início da mensagem são inspecionados por [`sniff_request_id`].
pub const ID_SNIFF_BYTES: usize = 1024;

/// Extrai o `id` de uma requisição que não pôde ser lida inteira (grande demais
/// ou JSON inválido), olhando só o começo dela. Funciona porque os clientes
/// serializam `id` antes de `params` (ordem dos campos de [`Request`]).
/// Retorna `None` se não encontrar um `"id": <inteiro>` no prefixo.
pub fn sniff_request_id(msg: &[u8]) -> Option<u64> {
    let head = &msg[..msg.len().min(ID_SNIFF_BYTES)];
    let text = String::from_utf8_lossy(head);
    let mut rest = text.as_ref();
    while let Some(pos) = rest.find("\"id\"") {
        let after = rest[pos + 4..].trim_start();
        if let Some(v) = after.strip_prefix(':') {
            let digits: String = v
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return digits.parse().ok();
            }
        }
        rest = &rest[pos + 4..];
    }
    None
}

// ---------- Envelope JSON-RPC ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub const PARSE: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL: i64 = -32603;
    /// Erros de aplicação (faixa -32099..=-32000 do JSON-RPC).
    pub const WORKTREE_DIRTY: i64 = -32010;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: Some(result),
            error: None,
        }
    }
    pub fn err(id: u64, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Mensagem push do daemon (sem `id`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Notification {
    pub jsonrpc: String,
    pub method: String,
    pub params: Value,
}

impl Notification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            method: method.into(),
            params,
        }
    }
}

/// Qualquer mensagem que trafega do daemon para o cliente.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ServerMessage {
    Response(Response),
    Notification(Notification),
}

/// Nomes de métodos — mantenha em sincronia com `apps/desktop/src/lib/protocol.ts`.
pub mod methods {
    pub const PING: &str = "app.ping";
    pub const PROJECT_LIST: &str = "project.list";
    pub const PROJECT_UPDATE_META: &str = "project.update_meta";
    pub const PIPELINE_RESOLVE: &str = "pipeline.resolve";
    pub const EV_PROJECT_UPDATED: &str = "project.updated";
    pub const EV_SETTINGS_UPDATED: &str = "settings.updated";
    pub const PROJECT_ADD: &str = "project.add";
    pub const PROJECT_REMOVE: &str = "project.remove";
    pub const WORKTREE_LIST: &str = "worktree.list";
    pub const WORKTREE_ADD: &str = "worktree.add";
    pub const WORKTREE_REMOVE: &str = "worktree.remove";
    pub const THREAD_LIST: &str = "thread.list";
    pub const THREAD_CREATE: &str = "thread.create";
    pub const THREAD_DELETE: &str = "thread.delete";
    pub const THREAD_MESSAGES: &str = "thread.messages";
    pub const THREAD_SEND: &str = "thread.send";
    pub const THREAD_CANCEL: &str = "thread.cancel";
    pub const AGENT_STATUS: &str = "agent.status";
    pub const AGENT_UPDATES: &str = "agent.updates";
    pub const AGENT_UPDATE_RUN: &str = "agent.update_run";
    /// Modelos que a CLI instalada oferece: `{agent, force?}` → [`AgentModels`].
    pub const AGENT_MODELS: &str = "agent.models";
    /// Limites de uso das assinaturas (janela de 5h e semanal): `{force?}` → [`AgentLimits`]`[]`.
    pub const AGENT_LIMITS: &str = "agent.limits";
    /// Uso recente lido dos logs locais da CLI: `{agent}` → [`AgentUsageHistory`].
    pub const AGENT_USAGE_HISTORY: &str = "agent.usage_history";
    pub const GIT_STATUS: &str = "git.status";
    pub const GIT_DIFF: &str = "git.diff";
    pub const GIT_LOG: &str = "git.log";
    pub const GIT_PRS: &str = "git.prs";
    pub const TASK_PR: &str = "task.pr";
    pub const TASK_PR_REVIEW: &str = "task.pr_review";
    /// Branches locais e remotas do repositório: `{root}` → `string[]` (atual primeiro).
    pub const GIT_BRANCHES: &str = "git.branches";
    /// Tarefas: `{project_id?}` → [`Task`]`[]`.
    pub const TASK_LIST: &str = "task.list";
    /// `{id}` → `{task, events, artifacts, threads}` ([`Task`], [`TaskEvent`]`[]`,
    /// [`TaskArtifact`]`[]`, [`TaskThreadRef`]`[]`).
    pub const TASK_GET: &str = "task.get";
    /// `{project_id, title, description?, base_branch?, priority?, stage?}` → [`Task`].
    pub const TASK_CREATE: &str = "task.create";
    /// `{id, title?, description?, base_branch?, priority?, agent_config?}` → [`Task`].
    pub const TASK_UPDATE: &str = "task.update";
    /// `{id, stage, before_id?}` → [`Task`].
    pub const TASK_MOVE: &str = "task.move";
    /// `{id}` → `null`.
    pub const TASK_DELETE: &str = "task.delete";
    /// `{task_id, source_path}` → [`TaskAttachment`].
    pub const TASK_ATTACH: &str = "task.attach";
    /// `{id}` (id do anexo) → `null`.
    pub const TASK_DETACH: &str = "task.detach";
    /// `{id}` → [`Task`] (exige `awaiting_approval`; passa para `implementing`/`queued`).
    pub const TASK_APPROVE: &str = "task.approve";
    /// `{id, feedback}` → [`Task`] (exige `awaiting_approval`; volta para `planning`/`queued`).
    pub const TASK_REQUEST_CHANGES: &str = "task.request_changes";
    /// `{id}` → [`Task`] (cancela a etapa em curso; worktree preservada).
    pub const TASK_CANCEL: &str = "task.cancel";
    /// `{id}` → [`Task`] (exige `error` ou `blocked`; reenfileira a mesma etapa).
    pub const TASK_RETRY: &str = "task.retry";
    /// `{}` → [`PipelineStatus`]-like `{max_concurrent, running, queued, active}`.
    pub const PIPELINE_STATUS: &str = "pipeline.status";
    /// Prepara arquivos: `{root, paths?}` (sem `paths` = tudo) → [`RepoStatus`].
    pub const GIT_STAGE: &str = "git.stage";
    /// Tira arquivos do índice, sem tocar no disco: `{root, paths?}` → [`RepoStatus`].
    pub const GIT_UNSTAGE: &str = "git.unstage";
    /// Descarta alterações fora do índice e apaga não rastreados: `{root, paths}` → [`RepoStatus`].
    pub const GIT_DISCARD: &str = "git.discard";
    /// `{root, message, all?, amend?}` → [`RepoStatus`]. `all` prepara tudo antes.
    pub const GIT_COMMIT: &str = "git.commit";
    /// `{root}` → [`RepoStatus`].
    pub const GIT_FETCH: &str = "git.fetch";
    /// `{root}` → [`RepoStatus`].
    pub const GIT_PULL: &str = "git.pull";
    /// `{root}` → [`RepoStatus`]. Sem upstream, publica o branch.
    pub const GIT_PUSH: &str = "git.push";
    pub const FS_TREE: &str = "fs.tree";
    pub const FS_READ: &str = "fs.read";
    pub const FS_WRITE: &str = "fs.write";
    /// Abre um shell num PTY: `{root, cols, rows}` → `{id}`.
    pub const TERM_OPEN: &str = "term.open";
    /// Envia entrada ao shell: `{id, data}`.
    pub const TERM_WRITE: &str = "term.write";
    /// `{id, cols, rows}`.
    pub const TERM_RESIZE: &str = "term.resize";
    /// Encerra o shell: `{id}`.
    pub const TERM_CLOSE: &str = "term.close";
    pub const SETTINGS_GET: &str = "settings.get";
    pub const SETTINGS_SET: &str = "settings.set";

    /// Notificações
    pub const EV_THREAD_EVENT: &str = "thread.event";
    pub const EV_THREAD_STATE: &str = "thread.state";
    /// `{task: Task}` — após create/update/move/attach/detach.
    pub const EV_TASK_UPDATED: &str = "task.updated";
    /// `{id}` — após delete.
    pub const EV_TASK_DELETED: &str = "task.deleted";
    /// Payload = resultado de `pipeline.status`; emitido quando as vagas mudam.
    pub const EV_PIPELINE_STATUS: &str = "pipeline.status";
    /// Progresso de `agent.update_run`: `{agent, state: running|done|error, output?, update?}`.
    pub const EV_AGENT_UPDATE: &str = "agent.update";
    /// Saída do terminal: `{id, data}` (UTF-8).
    pub const EV_TERM_OUTPUT: &str = "term.output";
    /// O shell terminou: `{id}`.
    pub const EV_TERM_EXIT: &str = "term.exit";
    /// O cliente ficou para trás e o daemon descartou notificações: recarregue o estado.
    pub const EV_RESYNC: &str = "daemon.resync";
}

// ---------- Domínio ----------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Gemini,
    Opencode,
}

impl AgentKind {
    pub const ALL: [AgentKind; 4] = [
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Gemini,
        AgentKind::Opencode,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Gemini => "gemini",
            AgentKind::Opencode => "opencode",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: i64,
    /// Nome do ícone na interface (`None` = pasta).
    #[serde(default)]
    pub icon: Option<String>,
    /// Cor do ícone em hex (`#rrggbb`).
    #[serde(default)]
    pub color: Option<String>,
    /// Agente usado por padrão em novas threads deste projeto.
    #[serde(default)]
    pub default_agent: Option<AgentKind>,
    /// Configuração de pipeline por etapa (sobrescreve a global).
    #[serde(default)]
    pub pipeline_config: Option<StageConfigs>,
}

/// Aparência e preferências opcionais de um projeto.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectMeta {
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub default_agent: Option<AgentKind>,
    #[serde(default)]
    pub pipeline_config: Option<StageConfigs>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub is_main: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThreadState {
    Idle,
    Running,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub worktree_path: String,
    pub agent: AgentKind,
    pub title: String,
    /// Id de sessão da CLI para continuar a conversa (`--resume` etc.).
    pub agent_session_id: Option<String>,
    pub state: ThreadState,
    pub created_at: i64,
    /// Task à qual a thread pertence (threads de etapa de pipeline). Ausente em threads livres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Etapa da pipeline em que a thread roda (só com `task_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<TaskStage>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub role: Role,
    pub content: String,
    pub created_at: i64,
}

/// Modo de permissão do agente durante um turno.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Pede aprovação para ações sensíveis (sem quem responda no modo headless, são negadas).
    Default,
    /// Aceita edições de arquivo automaticamente.
    AcceptEdits,
    /// O próprio agente decide o que aprovar (classificador de segurança).
    Auto,
    /// Aprova tudo, sem perguntar.
    BypassPermissions,
    /// Só planeja: lê e propõe, sem alterar nada.
    Plan,
}

/// Nível de raciocínio do modelo.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

/// Modelo oferecido por uma CLI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    /// Valor passado à CLI (`-m`/`--model`).
    pub id: String,
    pub label: String,
    /// Efforts aceitos pelo modelo (vazio = desconhecido ou não se aplica).
    #[serde(default)]
    pub efforts: Vec<Effort>,
    /// Descrição curta informada pela CLI, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Resposta de `agent.models`. `models` vazio = usar a lista fixa do app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentModels {
    pub agent: AgentKind,
    pub models: Vec<ModelInfo>,
    /// Por que a lista não pôde ser lida (CLI ausente, saída inválida…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Opções de execução de um turno (`thread.send`). Campos ausentes = padrão da CLI.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunOptions {
    /// Alias (`opus`, `sonnet`, `haiku`, `fable`) ou id completo do modelo.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
    /// Modo rápido (Claude e Codex): responde antes e consome mais da assinatura.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fast: bool,
}

/// Evento normalizado emitido por qualquer adapter de agente.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    SessionStarted {
        session_id: String,
    },
    Text {
        text: String,
    },
    ToolUse {
        name: String,
        input: String,
    },
    ToolResult {
        output: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cost_usd: Option<f64>,
    },
    Error {
        message: String,
    },
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThreadEventPayload {
    pub thread_id: String,
    pub event: AgentEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UsageTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub turns: u64,
}

/// Como uma CLI de agente foi instalada (deduzido do caminho do executável).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    /// Instalador nativo do Claude Code (`~/.local/share/claude/versions`).
    Native,
    /// Instalador standalone do Codex (`~/.codex/packages/standalone`).
    Standalone,
    /// Script `curl | bash` do OpenCode (`~/.opencode/bin`).
    Script,
    Npm,
    Bun,
    Pnpm,
    Yarn,
    Homebrew,
    Winget,
    Scoop,
    Chocolatey,
    Nix,
    Mise,
    Unknown,
}

/// Situação de atualização de uma CLI de agente.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentUpdate {
    pub agent: AgentKind,
    /// `None` = CLI não instalada (ou versão ilegível).
    pub installed_version: Option<String>,
    /// `None` quando não instalada.
    pub install_method: Option<InstallMethod>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    /// Comando que atualiza a instalação existente; `None` = sem comando seguro.
    pub update_command: Option<String>,
    /// O comando é o da própria CLI (`claude update`, `codex update`...).
    pub self_update: bool,
    /// O app pode executar a atualização (`agent.update_run`).
    pub can_run: bool,
    /// Falha ao consultar a versão mais recente (ex.: offline).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentStatus {
    pub agent: AgentKind,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    /// `None` = não foi possível determinar.
    pub logged_in: Option<bool>,
    /// Uso registrado pelas threads deste app.
    pub usage: UsageTotals,
}

/// Uma janela de limite da assinatura (ex.: 5h, semanal).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LimitWindow {
    /// Porcentagem já consumida da janela (0–100).
    pub used_percent: f64,
    /// Duração da janela em minutos (300 = 5h, 10080 = 7 dias).
    pub window_minutes: u32,
    /// Quando a janela reinicia (Unix, segundos). `None` = desconhecido/ociosa.
    pub resets_at: Option<i64>,
}

/// Limites da assinatura de uma CLI (Claude Pro/Max, ChatGPT Plus/Pro...).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentLimits {
    pub agent: AgentKind,
    /// Plano da assinatura (ex.: "pro", "max", "plus").
    pub plan: Option<String>,
    pub five_hour: Option<LimitWindow>,
    pub weekly: Option<LimitWindow>,
    /// Momento da leitura (Unix, segundos) — para o Codex, o do último evento no log.
    pub updated_at: Option<i64>,
    pub error: Option<String>,
}

/// Uso agregado num período recente (ex.: últimas 24h).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsagePeriod {
    /// Rótulo curto: "24h", "7d", "30d".
    pub label: String,
    pub hours: u32,
    /// Tokens totais (entrada + saída + cache).
    pub tokens: u64,
    /// Sessões com atividade no período.
    pub sessions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentUsageHistory {
    pub agent: AgentKind,
    pub periods: Vec<UsagePeriod>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileChange {
    pub path: String,
    /// Código de duas letras do `git status --porcelain` (ex.: " M", "??").
    pub code: String,
    /// Caminho anterior, em renomeações e cópias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RepoStatus {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<FileChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub subject: String,
    /// Hashes dos pais (dois ou mais em merges).
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub refs: Vec<CommitRef>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    /// Branch atual (ou `HEAD` destacado).
    Head,
    Branch,
    Remote,
    Tag,
}

/// Branch ou tag que aponta para um commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitRef {
    pub name: String,
    pub kind: RefKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub author: String,
    pub head_ref: String,
    pub url: String,
    pub is_draft: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrCheck {
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrDetail {
    #[serde(default)]
    pub head_oid: String,
    #[serde(default)]
    pub reviews: Vec<PrReview>,
    pub number: u64,
    pub title: String,
    pub state: String,
    pub author: String,
    pub head_ref: String,
    pub base_ref: String,
    pub url: String,
    pub is_draft: bool,
    pub body: String,
    pub mergeable: String,
    pub review_decision: String,
    pub checks: Vec<PrCheck>,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrReview {
    pub id: String,
    pub author: String,
    pub state: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrReviewEvent {
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileNode {
    pub name: String,
    /// Caminho relativo à raiz da worktree, com `/`.
    pub path: String,
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<FileNode>,
}

/// Raia do kanban (pipeline). Fase 1 só cria em `backlog`/`todo`; mover é livre.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStage {
    Backlog,
    Todo,
    Research,
    Planning,
    AwaitingApproval,
    Implementing,
    Review,
    PullRequest,
    Done,
    Canceled,
}

impl TaskStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskStage::Backlog => "backlog",
            TaskStage::Todo => "todo",
            TaskStage::Research => "research",
            TaskStage::Planning => "planning",
            TaskStage::AwaitingApproval => "awaiting_approval",
            TaskStage::Implementing => "implementing",
            TaskStage::Review => "review",
            TaskStage::PullRequest => "pull_request",
            TaskStage::Done => "done",
            TaskStage::Canceled => "canceled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "backlog" => TaskStage::Backlog,
            "todo" => TaskStage::Todo,
            "research" => TaskStage::Research,
            "planning" => TaskStage::Planning,
            "awaiting_approval" => TaskStage::AwaitingApproval,
            "implementing" => TaskStage::Implementing,
            "review" => TaskStage::Review,
            "pull_request" => TaskStage::PullRequest,
            "done" => TaskStage::Done,
            "canceled" => TaskStage::Canceled,
            _ => return None,
        })
    }
}

/// Situação de execução de uma task (independe da raia).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Idle,
    Queued,
    Running,
    WaitingHuman,
    Blocked,
    Error,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskStatus::Idle => "idle",
            TaskStatus::Queued => "queued",
            TaskStatus::Running => "running",
            TaskStatus::WaitingHuman => "waiting_human",
            TaskStatus::Blocked => "blocked",
            TaskStatus::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "idle" => TaskStatus::Idle,
            "queued" => TaskStatus::Queued,
            "running" => TaskStatus::Running,
            "waiting_human" => TaskStatus::WaitingHuman,
            "blocked" => TaskStatus::Blocked,
            "error" => TaskStatus::Error,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Low,
    Medium,
    High,
    Urgent,
}

impl TaskPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskPriority::Low => "low",
            TaskPriority::Medium => "medium",
            TaskPriority::High => "high",
            TaskPriority::Urgent => "urgent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "low" => TaskPriority::Low,
            "medium" => TaskPriority::Medium,
            "high" => TaskPriority::High,
            "urgent" => TaskPriority::Urgent,
            _ => return None,
        })
    }
}

/// Arquivo anexado a uma task (cópia dentro do data dir).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskAttachment {
    pub id: String,
    pub task_id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub path: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Task {
    #[serde(default)]
    pub usage: TaskUsage,
    #[serde(default)]
    pub pr_summary: Option<PrSummary>,
    pub id: String,
    /// Sequencial por projeto (1, 2, 3...) — usado em "task-<n>".
    pub number: i64,
    pub project_id: String,
    pub title: String,
    /// Markdown.
    pub description: String,
    pub base_branch: String,
    pub priority: TaskPriority,
    pub stage: TaskStage,
    /// Fase 1: `idle` (ou `queued` quando `stage` = `todo`).
    pub status: TaskStatus,
    /// Ordem dentro da raia (menor = primeiro).
    pub queue_pos: i64,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
    /// JSON livre (usado a partir da Fase 2).
    #[serde(default)]
    pub agent_config: Option<Value>,
    pub review_attempts: i64,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    pub pr_state: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub attachments: Vec<TaskAttachment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: Option<f64>,
    pub reports: u64,
    pub cost_reports: u64,
    pub unreported_threads: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskStageUsage {
    pub stage: Option<TaskStage>,
    pub agent: AgentKind,
    pub usage: TaskUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrSummary {
    pub checked_at: i64,
    pub mergeable: String,
    pub review_decision: String,
    pub checks: Vec<PrCheck>,
}

/// Entrada do histórico (timeline) de uma task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskEvent {
    pub id: String,
    pub task_id: String,
    pub kind: String,
    pub message: String,
    pub created_at: i64,
}

/// Entrada de artefato de uma task (resultado de uma etapa ou feedback do usuário).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskArtifact {
    pub id: String,
    pub task_id: String,
    pub stage: TaskStage,
    /// `research` | `plan` | `feedback` | `implementation` | `review` | `pr_body` | `pr_feedback`.
    pub kind: String,
    /// Incrementa por (task, kind): 1, 2, 3...
    pub version: i64,
    pub content: String,
    /// Thread que gerou o artefato (`None` para feedback do usuário).
    pub thread_id: Option<String>,
    pub created_at: i64,
}

/// Referência a uma thread de etapa de pipeline (para o detalhe da task).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskThreadRef {
    pub id: String,
    pub stage: TaskStage,
    pub state: ThreadState,
    pub agent: AgentKind,
    pub created_at: i64,
}

/// Etapa executada por agente na pipeline (a raia `todo` não tem agente).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStage {
    Research,
    Planning,
    Implementing,
    Review,
}

impl PipelineStage {
    pub const ALL: [PipelineStage; 4] = [
        PipelineStage::Research,
        PipelineStage::Planning,
        PipelineStage::Implementing,
        PipelineStage::Review,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            PipelineStage::Research => "research",
            PipelineStage::Planning => "planning",
            PipelineStage::Implementing => "implementing",
            PipelineStage::Review => "review",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Raia do kanban correspondente à etapa.
    pub fn task_stage(&self) -> TaskStage {
        match self {
            PipelineStage::Research => TaskStage::Research,
            PipelineStage::Planning => TaskStage::Planning,
            PipelineStage::Implementing => TaskStage::Implementing,
            PipelineStage::Review => TaskStage::Review,
        }
    }
}

/// Configuração de uma etapa. Campos ausentes = herdam do próximo nível
/// (task > projeto > global > padrões).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StageConfig {
    #[serde(default)]
    pub agent: Option<AgentKind>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
}

/// Configuração por etapa (usada em projeto, em settings globais e em `Task.agent_config`).
pub type StageConfigs = HashMap<PipelineStage, StageConfig>;

/// Lê `Task.agent_config` (JSON livre) tolerando lixo: chaves que não são etapa
/// e entradas inválidas são ignoradas; qualquer outra forma vira mapa vazio.
pub fn parse_stage_configs(v: &Value) -> StageConfigs {
    let Some(obj) = v.as_object() else {
        return HashMap::new();
    };
    obj.iter()
        .filter_map(|(k, cfg)| {
            let stage = PipelineStage::parse(k)?;
            let cfg = serde_json::from_value::<StageConfig>(cfg.clone()).ok()?;
            Some((stage, cfg))
        })
        .collect()
}

/// Resultado de [`resolve_stage`]: agente e opções prontas para `thread.send`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStage {
    pub agent: AgentKind,
    pub options: RunOptions,
}

/// Resolve agente e opções de uma etapa, campo a campo, na ordem:
/// `task` > `projeto` > `global` (`settings.pipeline.stages`).
/// O agente cai em `project_default_agent`, depois em `settings.default_agent`.
/// `permission_mode` padrão: `auto` em `implementing`, `plan` nas demais.
/// `model`/`effort` ausentes = padrão da CLI.
pub fn resolve_stage(
    stage: PipelineStage,
    task_cfg: &StageConfigs,
    project_cfg: &StageConfigs,
    settings: &Settings,
    project_default_agent: Option<AgentKind>,
) -> ResolvedStage {
    let layers: Vec<&StageConfig> = [
        task_cfg.get(&stage),
        project_cfg.get(&stage),
        settings.pipeline.stages.get(&stage),
    ]
    .into_iter()
    .flatten()
    .collect();
    let agent = layers
        .iter()
        .find_map(|c| c.agent)
        .or(project_default_agent)
        .unwrap_or(settings.default_agent);
    let model = layers.iter().find_map(|c| {
        c.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
    });
    let effort = layers.iter().find_map(|c| c.effort);
    let mut permission_mode =
        layers
            .iter()
            .find_map(|c| c.permission_mode)
            .unwrap_or(match stage {
                PipelineStage::Implementing => PermissionMode::Auto,
                _ => PermissionMode::Plan,
            });
    if stage == PipelineStage::Review {
        permission_mode = PermissionMode::Plan;
    }
    ResolvedStage {
        agent,
        options: RunOptions {
            model,
            effort,
            permission_mode: Some(permission_mode),
            fast: false,
        },
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    Task,
    Project,
    Global,
    ProjectDefault,
    AppDefault,
    CliDefault,
    StageDefault,
    Enforced,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StageSources {
    pub agent: ConfigSource,
    pub model: ConfigSource,
    pub effort: ConfigSource,
    pub permission_mode: ConfigSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EffectiveStage {
    pub stage: PipelineStage,
    pub agent: AgentKind,
    pub options: RunOptions,
    pub sources: StageSources,
}

pub fn explain_stage(
    stage: PipelineStage,
    task: &StageConfigs,
    project: &StageConfigs,
    settings: &Settings,
    project_agent: Option<AgentKind>,
) -> EffectiveStage {
    use ConfigSource::*;
    let layers = [
        (Task, task.get(&stage)),
        (Project, project.get(&stage)),
        (Global, settings.pipeline.stages.get(&stage)),
    ];
    let source = |has: fn(&StageConfig) -> bool, default| {
        layers
            .iter()
            .find_map(|(s, c)| c.filter(|c| has(c)).map(|_| *s))
            .unwrap_or(default)
    };
    let resolved = resolve_stage(stage, task, project, settings, project_agent);
    EffectiveStage {
        stage,
        agent: resolved.agent,
        options: resolved.options,
        sources: StageSources {
            agent: source(
                |c| c.agent.is_some(),
                if project_agent.is_some() {
                    ProjectDefault
                } else {
                    AppDefault
                },
            ),
            model: source(
                |c| c.model.as_ref().is_some_and(|m| !m.trim().is_empty()),
                CliDefault,
            ),
            effort: source(|c| c.effort.is_some(), CliDefault),
            permission_mode: if stage == PipelineStage::Review {
                Enforced
            } else {
                source(|c| c.permission_mode.is_some(), StageDefault)
            },
        },
    }
}

/// Decisão do agente de review.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
}

/// Saída estruturada do review, independente do provedor de agente.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewResult {
    pub verdict: ReviewVerdict,
    pub summary: String,
    pub findings: Vec<String>,
}

impl ReviewResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.summary.trim().is_empty() {
            return Err("review sem resumo");
        }
        if self.findings.iter().any(|f| f.trim().is_empty()) {
            return Err("review contém achado vazio");
        }
        if self.verdict == ReviewVerdict::ChangesRequested && self.findings.is_empty() {
            return Err("review reprovado sem achados");
        }
        Ok(())
    }
}

/// Configuração do pipeline global (`settings.pipeline`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PipelineSettings {
    /// Vagas simultâneas de etapas (mínimo 1).
    pub max_concurrent: u32,
    /// Reviews válidos por ciclo antes de bloquear uma reprovação.
    pub max_review_attempts: u32,
    /// Configuração global por etapa.
    pub stages: StageConfigs,
}

impl Default for PipelineSettings {
    fn default() -> Self {
        Self {
            max_concurrent: 2,
            max_review_attempts: 3,
            stages: HashMap::new(),
        }
    }
}

/// Situação do scheduler (`pipeline.status` e evento `pipeline.status`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PipelineStatus {
    pub max_concurrent: u32,
    /// Tasks com um worker ativo neste momento.
    pub running: usize,
    /// Tasks com `status = queued` (qualquer raia).
    pub queued: usize,
    /// Ids das tasks com worker ativo.
    pub active: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub default_agent: AgentKind,
    pub theme: String,
    /// Diretório onde novas worktrees são criadas (relativo ao projeto se não absoluto).
    pub worktree_root: String,
    /// Pipeline de tasks. Ausente em settings antigos = padrões.
    #[serde(default)]
    pub pipeline: PipelineSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_agent: AgentKind::Claude,
            theme: "dark".into(),
            worktree_root: "../.apex-worktrees".into(),
            pipeline: PipelineSettings::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_roundtrip_and_default_params() {
        let r: Request =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":7,"method":"app.ping"}"#).unwrap();
        assert_eq!(r.id, 7);
        assert_eq!(r.params, Value::Null);
        let back: Request = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(r, back);
    }

    #[test]
    fn response_omits_absent_fields() {
        let s = serde_json::to_string(&Response::ok(1, json!(true))).unwrap();
        assert!(!s.contains("error"));
        let s = serde_json::to_string(&Response::err(1, RpcError::new(-1, "x"))).unwrap();
        assert!(!s.contains("result"));
    }

    #[test]
    fn server_message_distinguishes_notification() {
        let n = serde_json::to_string(&Notification::new("thread.event", json!({}))).unwrap();
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(&n).unwrap(),
            ServerMessage::Notification(_)
        ));
        let r = serde_json::to_string(&Response::ok(3, json!(1))).unwrap();
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(&r).unwrap(),
            ServerMessage::Response(_)
        ));
    }

    #[test]
    fn agent_event_is_tagged_snake_case() {
        let v = serde_json::to_value(AgentEvent::ToolUse {
            name: "Bash".into(),
            input: "ls".into(),
        })
        .unwrap();
        assert_eq!(v, json!({"type":"tool_use","name":"Bash","input":"ls"}));
        assert_eq!(
            serde_json::to_value(AgentEvent::Done).unwrap(),
            json!({"type":"done"})
        );
    }

    #[test]
    fn sniffs_id_from_request_prefix() {
        let req =
            serde_json::to_string(&Request::new(42, "fs.write", json!({"content": "x"}))).unwrap();
        assert_eq!(sniff_request_id(req.as_bytes()), Some(42));
        assert_eq!(
            sniff_request_id(br#"{"jsonrpc":"2.0", "id" : 7 , "method":"#),
            Some(7)
        );
        assert_eq!(sniff_request_id(br#"{"id":"abc","method":"x"}"#), None);
        assert_eq!(sniff_request_id(b"lixo"), None);
        let mut long = vec![b' '; ID_SNIFF_BYTES];
        long.extend_from_slice(br#"{"id":1}"#);
        assert_eq!(
            sniff_request_id(&long),
            None,
            "id fora do prefixo é ignorado"
        );
    }

    #[test]
    fn task_enums_match_contract_strings() {
        let stages = [
            (TaskStage::Backlog, "backlog"),
            (TaskStage::AwaitingApproval, "awaiting_approval"),
            (TaskStage::PullRequest, "pull_request"),
            (TaskStage::Canceled, "canceled"),
        ];
        for (st, s) in stages {
            assert_eq!(st.as_str(), s);
            assert_eq!(TaskStage::parse(s), Some(st));
            assert_eq!(serde_json::to_value(st).unwrap(), json!(s));
        }
        assert_eq!(TaskStatus::WaitingHuman.as_str(), "waiting_human");
        assert_eq!(TaskStatus::parse("queued"), Some(TaskStatus::Queued));
        assert_eq!(TaskPriority::parse("urgent"), Some(TaskPriority::Urgent));
        assert_eq!(TaskStage::parse("nope"), None);
    }

    #[test]
    fn agent_kind_parse_and_serde() {
        for k in AgentKind::ALL {
            assert_eq!(AgentKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), json!(k.as_str()));
        }
        assert_eq!(AgentKind::parse("gpt"), None);
    }

    #[test]
    fn settings_without_pipeline_still_deserialize() {
        // JSON gravado antes da Fase 2 (sem `pipeline`).
        let old = r#"{"default_agent":"codex","theme":"light","worktree_root":"../wt"}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.default_agent, AgentKind::Codex);
        assert_eq!(s.pipeline, PipelineSettings::default());
        assert_eq!(s.pipeline.max_concurrent, 2);
        assert_eq!(s.pipeline.max_review_attempts, 3);
        assert!(s.pipeline.stages.is_empty());
    }

    #[test]
    fn settings_partial_pipeline_fills_defaults() {
        let raw = r#"{"default_agent":"claude","theme":"dark","worktree_root":"x",
            "pipeline":{"max_concurrent":4,"stages":{"research":{"agent":"gemini","effort":"high"}}}}"#;
        let s: Settings = serde_json::from_str(raw).unwrap();
        assert_eq!(s.pipeline.max_concurrent, 4);
        assert_eq!(s.pipeline.max_review_attempts, 3);
        let r = &s.pipeline.stages[&PipelineStage::Research];
        assert_eq!(r.agent, Some(AgentKind::Gemini));
        assert_eq!(r.effort, Some(Effort::High));
        // ida e volta mantém a forma snake_case das chaves
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["pipeline"]["stages"]["research"]["agent"], "gemini");
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), s);
    }

    #[test]
    fn thread_task_fields_are_optional_on_the_wire() {
        let base = Thread {
            id: "t".into(),
            project_id: "p".into(),
            worktree_path: "/w".into(),
            agent: AgentKind::Claude,
            title: "x".into(),
            agent_session_id: None,
            state: ThreadState::Idle,
            created_at: 1,
            task_id: None,
            stage: None,
        };
        let v = serde_json::to_value(&base).unwrap();
        assert!(v.get("task_id").is_none() && v.get("stage").is_none());
        // JSON antigo (sem os campos) desserializa
        let old: Thread = serde_json::from_value(v).unwrap();
        assert_eq!(old, base);
        let with = Thread {
            task_id: Some("T".into()),
            stage: Some(TaskStage::Research),
            ..base
        };
        let v = serde_json::to_value(&with).unwrap();
        assert_eq!(v["stage"], "research");
        assert_eq!(serde_json::from_value::<Thread>(v).unwrap(), with);
    }

    #[test]
    fn pipeline_stage_strings_and_task_stage_mapping() {
        for st in PipelineStage::ALL {
            assert_eq!(PipelineStage::parse(st.as_str()), Some(st));
            assert_eq!(serde_json::to_value(st).unwrap(), json!(st.as_str()));
        }
        assert_eq!(PipelineStage::parse("backlog"), None);
        assert_eq!(PipelineStage::Planning.task_stage(), TaskStage::Planning);
        assert_eq!(PipelineStage::Review.task_stage(), TaskStage::Review);
    }

    #[test]
    fn project_pipeline_config_roundtrip() {
        let mut cfg = StageConfigs::new();
        cfg.insert(
            PipelineStage::Implementing,
            StageConfig {
                model: Some("opus".into()),
                ..Default::default()
            },
        );
        let p = Project {
            id: "p".into(),
            name: "n".into(),
            path: "/p".into(),
            created_at: 1,
            icon: None,
            color: None,
            default_agent: None,
            pipeline_config: Some(cfg.clone()),
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["pipeline_config"]["implementing"]["model"], "opus");
        assert_eq!(
            serde_json::from_value::<Project>(v)
                .unwrap()
                .pipeline_config,
            Some(cfg)
        );
        // JSON antigo sem o campo
        let old: Project =
            serde_json::from_value(json!({"id":"p","name":"n","path":"/p","created_at":1}))
                .unwrap();
        assert_eq!(old.pipeline_config, None);
    }

    #[test]
    fn parse_stage_configs_ignores_garbage() {
        let v = json!({
            "research": {"agent": "codex", "effort": "max", "extra": true},
            "planning": {"agent": "nao-existe"},
            "implementing": "lixo",
            "review": null,
            "backlog": {"agent": "claude"},
            "model": "opus"
        });
        let m = parse_stage_configs(&v);
        assert_eq!(m.len(), 1, "só research é válido");
        assert_eq!(m[&PipelineStage::Research].agent, Some(AgentKind::Codex));
        assert_eq!(m[&PipelineStage::Research].effort, Some(Effort::Max));
        assert!(parse_stage_configs(&json!("texto")).is_empty());
        assert!(parse_stage_configs(&Value::Null).is_empty());
    }

    fn cfg(entries: &[(PipelineStage, StageConfig)]) -> StageConfigs {
        entries.iter().cloned().collect()
    }

    #[test]
    fn resolve_stage_precedence_is_task_project_global() {
        let mut settings = Settings {
            default_agent: AgentKind::Claude,
            ..Settings::default()
        };
        settings.pipeline.stages = cfg(&[(
            PipelineStage::Research,
            StageConfig {
                agent: Some(AgentKind::Gemini),
                model: Some("global-m".into()),
                effort: Some(Effort::Low),
                permission_mode: Some(PermissionMode::AcceptEdits),
            },
        )]);
        let project = cfg(&[(
            PipelineStage::Research,
            StageConfig {
                model: Some("proj-m".into()),
                effort: Some(Effort::Medium),
                ..Default::default()
            },
        )]);
        let task = cfg(&[(
            PipelineStage::Research,
            StageConfig {
                effort: Some(Effort::High),
                ..Default::default()
            },
        )]);

        // tudo de uma vez: task define effort; projeto define model; global define agent e permissão
        let r = resolve_stage(
            PipelineStage::Research,
            &task,
            &project,
            &settings,
            Some(AgentKind::Codex),
        );
        assert_eq!(
            r.agent,
            AgentKind::Gemini,
            "agente da configuração global vence project.default_agent"
        );
        assert_eq!(r.options.effort, Some(Effort::High));
        assert_eq!(r.options.model.as_deref(), Some("proj-m"));
        assert_eq!(r.options.permission_mode, Some(PermissionMode::AcceptEdits));

        // sem nada por etapa: project.default_agent, depois settings.default_agent
        let none = StageConfigs::new();
        let r = resolve_stage(
            PipelineStage::Planning,
            &none,
            &none,
            &settings,
            Some(AgentKind::Codex),
        );
        assert_eq!(r.agent, AgentKind::Codex);
        let r = resolve_stage(PipelineStage::Planning, &none, &none, &settings, None);
        assert_eq!(r.agent, AgentKind::Claude);
        assert_eq!(
            r.options,
            RunOptions {
                model: None,
                effort: None,
                permission_mode: Some(PermissionMode::Plan),
                fast: false,
            }
        );

        // task sobrescreve o agente de projeto e global
        let task_agent = cfg(&[(
            PipelineStage::Planning,
            StageConfig {
                agent: Some(AgentKind::Opencode),
                ..Default::default()
            },
        )]);
        let project_agent = cfg(&[(
            PipelineStage::Planning,
            StageConfig {
                agent: Some(AgentKind::Gemini),
                ..Default::default()
            },
        )]);
        let r = resolve_stage(
            PipelineStage::Planning,
            &task_agent,
            &project_agent,
            &settings,
            None,
        );
        assert_eq!(r.agent, AgentKind::Opencode);
        let r = resolve_stage(
            PipelineStage::Planning,
            &none,
            &project_agent,
            &settings,
            Some(AgentKind::Codex),
        );
        assert_eq!(r.agent, AgentKind::Gemini);
    }

    #[test]
    fn resolve_stage_permission_defaults_per_stage() {
        let s = Settings::default();
        let none = StageConfigs::new();
        for st in [
            PipelineStage::Research,
            PipelineStage::Planning,
            PipelineStage::Review,
        ] {
            let r = resolve_stage(st, &none, &none, &s, None);
            assert_eq!(
                r.options.permission_mode,
                Some(PermissionMode::Plan),
                "{st:?}"
            );
        }
        let r = resolve_stage(PipelineStage::Implementing, &none, &none, &s, None);
        assert_eq!(r.options.permission_mode, Some(PermissionMode::Auto));
        // modelo em branco não conta como configurado
        let blank = cfg(&[(
            PipelineStage::Review,
            StageConfig {
                model: Some("  ".into()),
                ..Default::default()
            },
        )]);
        assert_eq!(
            resolve_stage(PipelineStage::Review, &blank, &none, &s, None)
                .options
                .model,
            None
        );
    }
}
