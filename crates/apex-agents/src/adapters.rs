use std::path::PathBuf;

use apex_protocol::{AgentEvent, AgentKind, Effort, PermissionMode, RunOptions};
use serde_json::Value;

use crate::{env_or_home, prompt_arg, AgentAdapter, CommandSpec};

fn json(line: &str) -> Option<Value> {
    let l = line.trim();
    if !l.starts_with('{') {
        return None;
    }
    serde_json::from_str(l).ok()
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

fn spec(program: &str, args: Vec<String>, cwd: PathBuf) -> CommandSpec {
    CommandSpec {
        program: program.into(),
        args,
        cwd,
    }
}

/// Nome de modelo seguro para virar argumento (alias ou id, ex.: `claude-opus-5-5[1m]`).
fn valid_model(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 100
        && !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:[]/@".contains(c))
}

/// Insere flags antes do `--` que separa o prompt (ou no fim, se não houver).
fn insert_flags(spec: &mut CommandSpec, extra: Vec<String>) {
    let at = spec
        .args
        .iter()
        .position(|a| a == "--")
        .unwrap_or(spec.args.len());
    spec.args.splice(at..at, extra);
}

fn effort_str(e: Effort) -> &'static str {
    match e {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Xhigh => "xhigh",
        Effort::Max => "max",
    }
}

fn model_of(opts: &RunOptions) -> Option<&str> {
    opts.model
        .as_deref()
        .map(str::trim)
        .filter(|m| valid_model(m))
}

// ---------------- Claude Code ----------------
pub struct Claude;

impl AgentAdapter for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }
    fn binary(&self) -> &'static str {
        "claude"
    }
    fn credential_paths(&self) -> Vec<PathBuf> {
        env_or_home(
            "CLAUDE_CONFIG_DIR",
            ".credentials.json",
            ".claude/.credentials.json",
        )
    }
    fn command(&self, prompt: &str, session: Option<&str>, cwd: PathBuf) -> CommandSpec {
        let mut a: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose"]
            .map(String::from)
            .into();
        if let Some(id) = session {
            a.extend(["--resume".into(), id.into()]);
        }
        a.push("--".into());
        a.push(prompt_arg(prompt));
        spec("claude", a, cwd)
    }
    fn apply_options(&self, spec: &mut CommandSpec, opts: &RunOptions) {
        let mut extra: Vec<String> = vec![];
        if let Some(m) = model_of(opts) {
            extra.extend(["--model".into(), m.into()]);
        }
        if let Some(e) = opts.effort {
            extra.extend(["--effort".into(), effort_str(e).into()]);
        }
        if let Some(p) = opts.permission_mode {
            let p = match p {
                PermissionMode::Default => "default",
                PermissionMode::AcceptEdits => "acceptEdits",
                PermissionMode::Auto => "auto",
                PermissionMode::BypassPermissions => "bypassPermissions",
                PermissionMode::Plan => "plan",
            };
            extra.extend(["--permission-mode".into(), p.into()]);
        }
        if opts.fast {
            // fora do modo interativo a CLI só liga o modo rápido se pedido assim
            extra.extend(["--settings".into(), r#"{"fastMode":true}"#.into()]);
        }
        insert_flags(spec, extra);
    }
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json(line) else { return vec![] };
        let mut out = vec![];
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => out.push(AgentEvent::SessionStarted {
                session_id: s(&v["session_id"]),
            }),
            Some("assistant") => {
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => out.push(AgentEvent::Text {
                            text: s(&c["text"]),
                        }),
                        Some("tool_use") => out.push(AgentEvent::ToolUse {
                            name: s(&c["name"]),
                            input: s(&c["input"]),
                        }),
                        _ => {}
                    }
                }
            }
            Some("user") => {
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] == "tool_result" {
                        out.push(AgentEvent::ToolResult {
                            output: s(&c["content"]),
                        });
                    }
                }
            }
            Some("result") => {
                out.push(AgentEvent::Usage {
                    input_tokens: u(&v["usage"]["input_tokens"]),
                    output_tokens: u(&v["usage"]["output_tokens"]),
                    cost_usd: v["total_cost_usd"].as_f64(),
                });
                if v["is_error"] == true {
                    out.push(AgentEvent::Error {
                        message: s(&v["result"]),
                    });
                }
                out.push(AgentEvent::Done);
            }
            _ => {}
        }
        out
    }
}

// ---------------- Codex CLI ----------------
pub struct Codex;

impl AgentAdapter for Codex {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }
    fn binary(&self) -> &'static str {
        "codex"
    }
    fn credential_paths(&self) -> Vec<PathBuf> {
        env_or_home("CODEX_HOME", "auth.json", ".codex/auth.json")
    }
    fn command(&self, prompt: &str, session: Option<&str>, cwd: PathBuf) -> CommandSpec {
        let mut a: Vec<String> = vec!["exec".into()];
        if let Some(id) = session {
            a.extend(["resume".into(), id.into()]);
        }
        a.extend([
            "--json".into(),
            "--skip-git-repo-check".into(),
            "--".into(),
            prompt_arg(prompt),
        ]);
        spec("codex", a, cwd)
    }
    /// Usa `-c chave=valor` porque `exec resume` não aceita `--sandbox`/`--approve-for-me`.
    fn apply_options(&self, spec: &mut CommandSpec, opts: &RunOptions) {
        let mut extra: Vec<String> = vec![];
        let mut cfg = |k: &str, v: &str| extra.extend(["-c".into(), format!("{k}=\"{v}\"")]);
        if let Some(e) = opts.effort {
            cfg("model_reasoning_effort", effort_str(e));
        }
        if opts.fast {
            cfg("service_tier", "fast");
        }
        match opts.permission_mode {
            // Edita dentro da worktree; pedidos de escalonamento passam pela revisão automática.
            Some(PermissionMode::Auto) => {
                cfg("sandbox_mode", "workspace-write");
                cfg("approval_policy", "on-request");
                cfg("approvals_reviewer", "auto_review");
            }
            // Edita dentro da worktree; nada além disso é aprovado.
            Some(PermissionMode::AcceptEdits) => {
                cfg("sandbox_mode", "workspace-write");
                cfg("approval_policy", "never");
            }
            // Só leitura: o agente analisa e propõe, sem alterar arquivos.
            Some(PermissionMode::Plan) => {
                cfg("sandbox_mode", "read-only");
                cfg("approval_policy", "never");
            }
            Some(PermissionMode::BypassPermissions) | Some(PermissionMode::Default) | None => {}
        }
        if opts.permission_mode == Some(PermissionMode::BypassPermissions) {
            extra.push("--dangerously-bypass-approvals-and-sandbox".into());
        }
        if let Some(m) = model_of(opts) {
            extra.extend(["-m".into(), m.into()]);
        }
        insert_flags(spec, extra);
    }
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json(line) else { return vec![] };
        match v["type"].as_str() {
            Some("thread.started") => {
                vec![AgentEvent::SessionStarted {
                    session_id: s(&v["thread_id"]),
                }]
            }
            Some("item.started") if v["item"]["type"] == "command_execution" => {
                vec![AgentEvent::ToolUse {
                    name: "shell".into(),
                    input: s(&v["item"]["command"]),
                }]
            }
            Some("item.completed") => {
                let it = &v["item"];
                match it["type"].as_str() {
                    Some("agent_message") => vec![AgentEvent::Text {
                        text: s(&it["text"]),
                    }],
                    Some("command_execution") => {
                        vec![AgentEvent::ToolResult {
                            output: s(&it["aggregated_output"]),
                        }]
                    }
                    Some("file_change") => vec![AgentEvent::ToolUse {
                        name: "file_change".into(),
                        input: s(&it["changes"]),
                    }],
                    _ => vec![],
                }
            }
            Some("turn.completed") => vec![
                AgentEvent::Usage {
                    input_tokens: u(&v["usage"]["input_tokens"]),
                    output_tokens: u(&v["usage"]["output_tokens"]),
                    cost_usd: None,
                },
                AgentEvent::Done,
            ],
            Some("turn.failed") => vec![
                AgentEvent::Error {
                    message: s(&v["error"]["message"]),
                },
                AgentEvent::Done,
            ],
            Some("error") => vec![AgentEvent::Error {
                message: s(&v["message"]),
            }],
            _ => vec![],
        }
    }
}

// ---------------- Gemini CLI ----------------
pub struct Gemini;

impl AgentAdapter for Gemini {
    fn kind(&self) -> AgentKind {
        AgentKind::Gemini
    }
    fn binary(&self) -> &'static str {
        "gemini"
    }
    fn credential_paths(&self) -> Vec<PathBuf> {
        env_or_home(
            "GEMINI_CLI_HOME",
            ".gemini/oauth_creds.json",
            ".gemini/oauth_creds.json",
        )
    }
    fn command(&self, prompt: &str, session: Option<&str>, cwd: PathBuf) -> CommandSpec {
        let mut a: Vec<String> = vec!["--output-format".into(), "stream-json".into()];
        if let Some(id) = session {
            a.extend(["--resume".into(), id.into()]);
        }
        a.extend(["-p".into(), prompt_arg(prompt)]);
        spec("gemini", a, cwd)
    }
    /// Gemini não expõe effort por flag; ele é ignorado.
    fn apply_options(&self, spec: &mut CommandSpec, opts: &RunOptions) {
        let mut extra: Vec<String> = vec![];
        if let Some(m) = model_of(opts) {
            extra.extend(["--model".into(), m.into()]);
        }
        let mode = match opts.permission_mode {
            Some(PermissionMode::BypassPermissions) => Some("yolo"),
            Some(PermissionMode::AcceptEdits) | Some(PermissionMode::Auto) => Some("auto_edit"),
            Some(PermissionMode::Plan) => Some("plan"),
            Some(PermissionMode::Default) => Some("default"),
            None => None,
        };
        if let Some(mode) = mode {
            extra.extend(["--approval-mode".into(), mode.into()]);
        }
        // O prompt do Gemini vem em `-p <prompt>`: as flags entram antes do `-p`.
        let at = spec
            .args
            .iter()
            .position(|a| a == "-p")
            .unwrap_or(spec.args.len());
        spec.args.splice(at..at, extra);
    }
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json(line) else { return vec![] };
        match v["type"].as_str() {
            Some("init") => vec![AgentEvent::SessionStarted {
                session_id: s(&v["session_id"]),
            }],
            Some("message") if v["role"] == "assistant" => {
                vec![AgentEvent::Text {
                    text: s(&v["content"]),
                }]
            }
            Some("tool_use") => vec![AgentEvent::ToolUse {
                name: s(&v["tool_name"]),
                input: s(&v["parameters"]),
            }],
            Some("tool_result") => vec![AgentEvent::ToolResult {
                output: s(&v["output"]),
            }],
            Some("error") => vec![AgentEvent::Error {
                message: s(&v["message"]),
            }],
            Some("result") => {
                let st = &v["stats"];
                vec![
                    AgentEvent::Usage {
                        input_tokens: u(&st["input_tokens"]),
                        output_tokens: u(&st["output_tokens"]),
                        cost_usd: None,
                    },
                    AgentEvent::Done,
                ]
            }
            _ => vec![],
        }
    }
}

// ---------------- OpenCode ----------------
pub struct Opencode;

impl AgentAdapter for Opencode {
    fn kind(&self) -> AgentKind {
        AgentKind::Opencode
    }
    fn binary(&self) -> &'static str {
        "opencode"
    }
    fn credential_paths(&self) -> Vec<PathBuf> {
        env_or_home(
            "XDG_DATA_HOME",
            "opencode/auth.json",
            ".local/share/opencode/auth.json",
        )
    }
    fn command(&self, prompt: &str, session: Option<&str>, cwd: PathBuf) -> CommandSpec {
        let mut a: Vec<String> = vec!["run".into(), "--format".into(), "json".into()];
        if let Some(id) = session {
            a.extend(["--session".into(), id.into()]);
        }
        a.extend(["--".into(), prompt_arg(prompt)]);
        spec("opencode", a, cwd)
    }
    /// Modelo no formato `provedor/modelo`. Effort ignorado: as variantes dependem do modelo.
    fn apply_options(&self, spec: &mut CommandSpec, opts: &RunOptions) {
        let mut extra: Vec<String> = vec![];
        if let Some(m) = model_of(opts) {
            extra.extend(["--model".into(), m.into()]);
        }
        match opts.permission_mode {
            Some(PermissionMode::BypassPermissions) => extra.push("--auto".into()),
            Some(PermissionMode::Plan) => extra.extend(["--agent".into(), "plan".into()]),
            _ => {}
        }
        insert_flags(spec, extra);
    }
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json(line) else { return vec![] };
        let mut out = vec![];
        // Todo evento carrega sessionID; o primeiro define a sessão.
        if let Some(id) = v["sessionID"].as_str() {
            out.push(AgentEvent::SessionStarted {
                session_id: id.into(),
            });
        }
        let part = &v["part"];
        match v["type"].as_str() {
            Some("text") => out.push(AgentEvent::Text {
                text: s(&part["text"]),
            }),
            Some("tool_use") => {
                out.push(AgentEvent::ToolUse {
                    name: s(&part["tool"]),
                    input: s(&part["state"]["input"]),
                });
                if let Some(o) = part["state"]["output"].as_str() {
                    out.push(AgentEvent::ToolResult { output: o.into() });
                }
            }
            Some("step_finish") => out.push(AgentEvent::Usage {
                input_tokens: u(&part["tokens"]["input"]),
                output_tokens: u(&part["tokens"]["output"]),
                cost_usd: part["cost"].as_f64(),
            }),
            Some("error") => out.push(AgentEvent::Error {
                message: s(&v["error"]),
            }),
            _ => {}
        }
        out
    }
}
