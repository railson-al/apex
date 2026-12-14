//! Contrato compartilhado entre o daemon `asafd` e qualquer UI (Tauri, SwiftUI).
//!
//! Transporte: JSON-RPC 2.0, uma mensagem JSON por linha (newline-delimited),
//! via Unix socket (Linux/macOS) ou named pipe (Windows).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Incrementar ao adicionar/alterar métodos: o app recusa daemons de outra versão.
/// 2: metadados de projeto, `agent.updates`, `agent.update_run`.
/// 3: `agent.models`.
/// 6: escrita no git (`git.stage` … `git.push`), refs e pais em `git.log`.
pub const PROTOCOL_VERSION: u32 = 6;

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
    /// Progresso de `agent.update_run`: `{agent, state: running|done|error, output?, update?}`.
    pub const EV_AGENT_UPDATE: &str = "agent.update";
    /// Saída do terminal: `{id, data}` (UTF-8).
    pub const EV_TERM_OUTPUT: &str = "term.output";
    /// O shell terminou: `{id}`.
    pub const EV_TERM_EXIT: &str = "term.exit";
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
pub struct FileNode {
    pub name: String,
    /// Caminho relativo à raiz da worktree, com `/`.
    pub path: String,
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<FileNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub default_agent: AgentKind,
    pub theme: String,
    /// Diretório onde novas worktrees são criadas (relativo ao projeto se não absoluto).
    pub worktree_root: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_agent: AgentKind::Claude,
            theme: "dark".into(),
            worktree_root: "../.asaf-worktrees".into(),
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
    fn agent_kind_parse_and_serde() {
        for k in AgentKind::ALL {
            assert_eq!(AgentKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), json!(k.as_str()));
        }
        assert_eq!(AgentKind::parse("gpt"), None);
    }
}
