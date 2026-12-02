use std::path::PathBuf;

use asaf_protocol::{AgentEvent, AgentKind};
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
