//! Adapters que executam as CLIs locais (claude, codex, gemini, opencode) usando
//! as assinaturas já autenticadas do usuário, e normalizam a saída em `AgentEvent`.

pub mod adapters;
pub mod limits;
pub mod models;
pub mod runner;
pub mod status;
pub mod updates;

use std::path::PathBuf;

use asaf_protocol::{AgentEvent, AgentKind, RunOptions};

/// Invocação de processo, independente de SO.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// Contrato de cada CLI.
pub trait AgentAdapter: Send + Sync {
    fn kind(&self) -> AgentKind;
    /// Nome do executável no PATH.
    fn binary(&self) -> &'static str;
    /// Comando para um turno. `session` = id para continuar a conversa.
    fn command(&self, prompt: &str, session: Option<&str>, cwd: PathBuf) -> CommandSpec;
    /// Converte uma linha de stdout (JSONL) em eventos normalizados.
    fn parse_line(&self, line: &str) -> Vec<AgentEvent>;
    /// Arquivos cuja existência indica login local (já resolvidos com env/HOME).
    fn credential_paths(&self) -> Vec<PathBuf>;
    /// Aplica modelo/effort/modo ao comando. Padrão: ignora (CLI sem suporte).
    fn apply_options(&self, _spec: &mut CommandSpec, _opts: &RunOptions) {}
}

pub fn adapter_for(kind: AgentKind) -> Box<dyn AgentAdapter> {
    match kind {
        AgentKind::Claude => Box::new(adapters::Claude),
        AgentKind::Codex => Box::new(adapters::Codex),
        AgentKind::Gemini => Box::new(adapters::Gemini),
        AgentKind::Opencode => Box::new(adapters::Opencode),
    }
}

/// `$VAR/<file>` se a variável existir, senão `$HOME/<fallback>`.
pub(crate) fn env_or_home(var: &str, file: &str, fallback: &str) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(d) = std::env::var_os(var).filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d).join(file));
    }
    if let Some(h) = asaf_platform::home_dir() {
        v.push(h.join(fallback));
    }
    v
}

/// Garante que o prompt nunca seja interpretado como flag pela CLI.
pub(crate) fn prompt_arg(prompt: &str) -> String {
    if prompt.starts_with('-') {
        format!(" {prompt}")
    } else {
        prompt.to_string()
    }
}
