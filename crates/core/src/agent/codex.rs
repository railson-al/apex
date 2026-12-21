//! Codex: `codex app-server`, JSON-RPC over stdio (no `jsonrpc` field).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use serde_json::{Value, json};

use super::io::{Gone, Out, Protocol, count_lines, rel, set, short, text};
use super::{Access, AgentEvent, SessionConfig, TurnEnd};
use crate::error::{Error, Result};
use crate::model::{Activity, ActivityKind, PermissionDecision, RequestId, ToolCall, ToolStatus};

pub(crate) fn args(c: &SessionConfig) -> Vec<String> {
    let mut a = server_args(c.env.api_key.is_some());
    if c.access == Access::Sandboxed {
        a.extend(git_env_args(&c.env.vars));
    }
    a
}

/// Codex filters the environment of the commands it runs (by default it drops names with
/// `KEY`, and the user may keep only a core set), so git settings meant for them would be
/// lost or cut in half. `shell_environment_policy.set` is applied after the filters. One
/// flag per variable adds to what the user has there instead of replacing it.
fn git_env_args(vars: &[(String, String)]) -> Vec<String> {
    vars.iter()
        .filter(|(name, _)| name.starts_with("GIT_CONFIG_"))
        .flat_map(|(name, value)| {
            // A JSON string is also a TOML basic string.
            let value = Value::String(value.clone());
            [
                "-c".to_owned(),
                format!("shell_environment_policy.set.{name}={value}"),
            ]
        })
        .collect()
}

pub(crate) fn server_args(with_key: bool) -> Vec<String> {
    let mut a = vec!["app-server".to_owned()];
    if with_key {
        // The key is logged in over the protocol and must never be written to CODEX_HOME.
        a.extend([
            "-c".to_owned(),
            "cli_auth_credentials_store=ephemeral".to_owned(),
        ]);
    }
    a
}

/// Approval policy, sandbox mode and the same sandbox as a turn override.
fn policy(access: Access) -> (&'static str, &'static str, Value) {
    let read_only = json!({"type": "readOnly", "networkAccess": false});
    let write = json!({"type": "workspaceWrite", "writableRoots": [], "networkAccess": false,
        "excludeTmpdirEnvVar": false, "excludeSlashTmp": false});
    match access {
        Access::ReadOnly => ("never", "read-only", read_only),
        Access::Ask => ("on-request", "read-only", read_only),
        Access::AutoEdit | Access::Sandboxed => ("on-request", "workspace-write", write),
    }
}

enum Req {
    Initialize,
    Login,
    Thread,
    Start,
    Steer(String),
    Interrupt,
}

enum Kind {
    Command,
    FileChange,
    Permissions(Value),
}

struct Approval {
    /// The JSON-RPC id to answer.
    id: Value,
    kind: Kind,
    available: Vec<Value>,
}

pub(crate) struct Codex {
    model: String,
    effort: Option<String>,
    cwd: PathBuf,
    approval: &'static str,
    sandbox: &'static str,
    sandbox_policy: Value,
    resume: Option<String>,
    instructions: Option<String>,
    api_key: Option<String>,

    next_id: i64,
    pending: HashMap<i64, Req>,
    thread: Option<String>,
    failed: Option<String>,
    /// Texts waiting for the thread or for the running turn to end; each starts its own turn.
    queue: VecDeque<String>,
    turn: Option<String>,
    starting: bool,
    want_interrupt: bool,

    streamed: HashSet<String>,
    open_text: Option<String>,
    tools: HashSet<String>,
    changes: HashMap<String, Vec<String>>,
    approvals: HashMap<String, Approval>,
    unknown: HashSet<String>,
    limited: bool,
    limit_sent: bool,
    last_reset: Option<i64>,
    /// A limit error arrived; `Limit` waits for the turn end so the reset time can still come.
    limit_pending: bool,
    turn_error: Option<String>,
}

impl Codex {
    pub fn new(c: &SessionConfig) -> Self {
        let (approval, sandbox, sandbox_policy) = policy(c.access);
        Self {
            model: c.model.clone(),
            effort: c.effort.clone(),
            cwd: c.cwd.clone(),
            approval,
            sandbox,
            sandbox_policy,
            resume: c.resume.clone(),
            instructions: c.append_system_prompt.clone(),
            api_key: c.env.api_key.as_ref().map(|k| k.expose().to_owned()),
            next_id: 0,
            pending: HashMap::new(),
            thread: None,
            failed: None,
            queue: VecDeque::new(),
            turn: None,
            starting: false,
            want_interrupt: false,
            streamed: HashSet::new(),
            open_text: None,
            tools: HashSet::new(),
            changes: HashMap::new(),
            approvals: HashMap::new(),
            unknown: HashSet::new(),
            limited: false,
            limit_sent: false,
            last_reset: None,
            limit_pending: false,
            turn_error: None,
        }
    }

    fn busy(&self) -> bool {
        self.starting || self.turn.is_some()
    }

    fn request(&mut self, req: Req, method: &str, params: Value, out: &mut Out) {
        self.next_id += 1;
        out.write(json!({"id": self.next_id, "method": method, "params": params}));
        self.pending.insert(self.next_id, req);
    }

    fn thread_params(&self) -> Value {
        let mut p = json!({
            "model": self.model, "cwd": self.cwd,
            "approvalPolicy": self.approval, "sandbox": self.sandbox,
        });
        if let Some(i) = &self.instructions {
            set(&mut p, "developerInstructions", json!(i));
        }
        p
    }

    fn open_thread(&mut self, out: &mut Out) {
        let mut params = self.thread_params();
        let method = match self.resume.clone() {
            Some(id) => {
                set(&mut params, "threadId", json!(id));
                "thread/resume"
            }
            None => "thread/start",
        };
        self.request(Req::Thread, method, params, out);
    }

    /// Policy and model go on every turn, so a resumed thread never keeps an older, wider one.
    fn start_turn(&mut self, input: String, out: &mut Out) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        self.starting = true;
        let mut p = json!({
            "threadId": thread,
            "input": [{"type": "text", "text": input, "text_elements": []}],
            "cwd": self.cwd, "model": self.model,
            "approvalPolicy": self.approval, "sandboxPolicy": self.sandbox_policy,
        });
        if let Some(e) = &self.effort {
            set(&mut p, "effort", json!(e));
        }
        self.request(Req::Start, "turn/start", p, out);
    }

    fn next_queued(&mut self, out: &mut Out) {
        if self.thread.is_some()
            && !self.busy()
            && self.failed.is_none()
            && let Some(next) = self.queue.pop_front()
        {
            self.start_turn(next, out);
        }
    }

    fn fail(&mut self, reason: String, out: &mut Out) {
        for _ in self.queue.drain(..) {
            out.emit(AgentEvent::TurnEnded(TurnEnd::Failed(reason.clone())));
        }
        self.failed = Some(reason);
    }

    fn limit(&mut self, resets_at: Option<i64>, out: &mut Out) {
        self.limited = true;
        if !self.limit_sent {
            self.limit_sent = true;
            out.emit(AgentEvent::Limit { resets_at });
        }
    }

    fn end_turn(&mut self, end: TurnEnd, out: &mut Out) {
        if self.open_text.take().is_some() {
            out.emit(AgentEvent::TextEnd);
        }
        for id in self.tools.drain() {
            out.emit(AgentEvent::ToolFinished {
                id,
                status: ToolStatus::Failed,
                added: None,
                removed: None,
            });
        }
        let was_busy = self.busy();
        self.approvals.clear();
        self.changes.clear();
        self.streamed.clear();
        self.turn = None;
        self.starting = false;
        self.want_interrupt = false;
        self.limit_sent = false;
        self.turn_error = None;
        self.limit_pending = false;
        if was_busy {
            out.emit(AgentEvent::TurnEnded(end));
        }
    }

    fn unknown(&mut self, name: String) {
        if self.unknown.insert(name.clone()) {
            tracing::warn!(event = %name, "unknown codex event skipped");
        }
    }

    fn response(&mut self, v: &Value, out: &mut Out) {
        let Some(req) = v
            .get("id")
            .and_then(Value::as_i64)
            .and_then(|id| self.pending.remove(&id))
        else {
            return;
        };
        let error = v
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| v.get("error").map(|e| e.to_string()));
        let result = v.get("result").unwrap_or(&Value::Null);
        match (req, error) {
            (Req::Initialize, None) => {
                out.write(json!({"method": "initialized"}));
                match self.api_key.clone() {
                    Some(key) => self.request(
                        Req::Login,
                        "account/login/start",
                        json!({"type": "apiKey", "apiKey": key}),
                        out,
                    ),
                    None => self.open_thread(out),
                }
            }
            (Req::Login, None) => self.open_thread(out),
            (Req::Thread, None) => {
                if let Some(id) = result.pointer("/thread/id").and_then(Value::as_str) {
                    self.thread = Some(id.to_owned());
                    out.emit(AgentEvent::SessionStarted {
                        session_id: id.to_owned(),
                    });
                    self.next_queued(out);
                } else {
                    self.fail("thread response without an id".into(), out);
                }
            }
            (Req::Initialize | Req::Login | Req::Thread, Some(e)) => {
                self.fail(format!("codex could not start the session: {e}"), out);
            }
            (Req::Start, None) => {
                if self.starting
                    && let Some(id) = result.pointer("/turn/id").and_then(Value::as_str)
                {
                    self.turn_known(id.to_owned(), out);
                }
            }
            (Req::Start, Some(e)) => {
                self.end_turn(TurnEnd::Failed(e), out);
                self.next_queued(out);
            }
            (Req::Steer(text), Some(_)) => {
                self.queue.push_back(text);
                self.next_queued(out);
            }
            (Req::Steer(_) | Req::Interrupt, _) => {}
        }
    }

    fn turn_known(&mut self, id: String, out: &mut Out) {
        self.starting = false;
        self.turn = Some(id);
        if self.want_interrupt {
            self.want_interrupt = false;
            self.interrupt(out);
        }
    }

    fn server_request(&mut self, v: &Value, out: &mut Out) {
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let key = id_key(&id);
        let method = text(v, "method").unwrap_or("");
        let p = v.get("params").unwrap_or(&Value::Null);
        let available = p
            .get("availableDecisions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (kind, activity, detail) = match method {
            "item/commandExecution/requestApproval" => {
                let command = strip_shell(text(p, "command").unwrap_or("")).to_owned();
                let mut detail = command.clone();
                if let Some(reason) = text(p, "reason") {
                    detail.push('\n');
                    detail.push_str(reason);
                }
                let activity = Activity {
                    kind: ActivityKind::Command,
                    target: short(&command, 80),
                };
                (Kind::Command, activity, detail)
            }
            "item/fileChange/requestApproval" => {
                let files = text(p, "itemId")
                    .and_then(|i| self.changes.get(i))
                    .cloned()
                    .unwrap_or_default();
                let activity = Activity {
                    kind: ActivityKind::Edit,
                    target: files_target(&files),
                };
                (Kind::FileChange, activity, files.join("\n"))
            }
            "item/permissions/requestApproval" => {
                let wanted = p.get("permissions").cloned().unwrap_or(Value::Null);
                let mut detail = text(p, "reason").unwrap_or("").to_owned();
                if !detail.is_empty() {
                    detail.push('\n');
                }
                detail.push_str(&wanted.to_string());
                let activity = Activity {
                    kind: ActivityKind::Other,
                    target: "permissions".into(),
                };
                (Kind::Permissions(wanted), activity, detail)
            }
            other => {
                self.unknown(format!("request/{other}"));
                out.write(json!({"id": id, "error": {"code": -32601,
                    "message": "not supported by this host; ask the user in plain text instead"}}));
                return;
            }
        };
        out.emit(AgentEvent::Permission {
            id: RequestId(key.clone()),
            activity,
            detail,
        });
        self.approvals.insert(
            key,
            Approval {
                id,
                kind,
                available,
            },
        );
    }

    fn notification(&mut self, v: &Value, out: &mut Out) {
        let method = text(v, "method").unwrap_or("");
        let p = v.get("params").unwrap_or(&Value::Null);
        if let (Some(ours), Some(theirs)) = (&self.thread, text(p, "threadId"))
            && ours != theirs
        {
            return;
        }
        match method {
            "turn/started" => {
                if let Some(id) = p.pointer("/turn/id").and_then(Value::as_str) {
                    self.turn_known(id.to_owned(), out);
                }
            }
            "item/started" => self.item_started(p.get("item").unwrap_or(&Value::Null), out),
            "item/completed" => self.item_completed(p.get("item").unwrap_or(&Value::Null), out),
            "item/agentMessage/delta" => {
                if let (Some(id), Some(d)) = (text(p, "itemId"), text(p, "delta")) {
                    self.streamed.insert(id.to_owned());
                    self.open_text = Some(id.to_owned());
                    out.emit(AgentEvent::TextDelta(d.to_owned()));
                }
            }
            "error" => {
                if p.get("willRetry").and_then(Value::as_bool) == Some(true) {
                    return;
                }
                let info = p.pointer("/error/codexErrorInfo").and_then(Value::as_str);
                self.turn_error =
                    text(p.get("error").unwrap_or(&Value::Null), "message").map(str::to_owned);
                if info
                    .is_some_and(|i| i == "usageLimitExceeded" || i.ends_with("SpendLimitExceeded"))
                {
                    self.limit_pending = true;
                }
            }
            "account/rateLimits/updated" => self.rate_limits(p.get("rateLimits"), out),
            "turn/completed" => self.turn_completed(p, out),
            "serverRequest/resolved" => {
                let key = id_key(p.get("requestId").unwrap_or(&Value::Null));
                if self.approvals.remove(&key).is_some() {
                    out.emit(AgentEvent::PermissionCancelled { id: RequestId(key) });
                }
            }
            "thread/started"
            | "thread/status/changed"
            | "thread/tokenUsage/updated"
            | "account/updated"
            | "turn/diff/updated"
            | "turn/plan/updated"
            | "hook/started"
            | "hook/completed"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryPartAdded"
            | "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta"
            | "item/plan/delta"
            | "thread/name/updated"
            | "mcpServer/startupStatus/updated" => {}
            other => self.unknown(other.to_owned()),
        }
    }

    fn rate_limits(&mut self, snapshot: Option<&Value>, out: &mut Out) {
        let Some(s) = snapshot else { return };
        // The window that is full decides when the account works again.
        let full: Vec<i64> = ["primary", "secondary"]
            .iter()
            .filter_map(|w| s.get(*w))
            .filter(|w| {
                w.get("usedPercent")
                    .and_then(Value::as_f64)
                    .is_some_and(|u| u >= 100.0)
            })
            .filter_map(|w| w.get("resetsAt").and_then(Value::as_i64))
            .collect();
        let reached = s.get("rateLimitReachedType").is_some_and(|r| !r.is_null());
        let any_full = ["primary", "secondary"]
            .iter()
            .filter_map(|w| s.get(*w))
            .any(|w| {
                w.get("usedPercent")
                    .and_then(Value::as_f64)
                    .is_some_and(|u| u >= 100.0)
            });
        self.last_reset = full.iter().max().map(|s| s.saturating_mul(1000));
        if reached || any_full {
            let at = self.last_reset;
            self.limit(at, out);
        } else if self.limited {
            self.limited = false;
            out.emit(AgentEvent::LimitCleared);
        }
    }

    fn turn_completed(&mut self, p: &Value, out: &mut Out) {
        let turn = p.get("turn").unwrap_or(&Value::Null);
        if let (Some(ours), Some(done)) = (&self.turn, text(turn, "id"))
            && ours != done
        {
            return;
        }
        let end = match text(turn, "status") {
            Some("completed") => TurnEnd::Completed,
            Some("interrupted") => TurnEnd::Interrupted,
            _ => TurnEnd::Failed(
                turn.pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| self.turn_error.clone())
                    .unwrap_or_else(|| "the turn failed".into()),
            ),
        };
        if self.limit_pending {
            let at = self.last_reset;
            self.limit(at, out);
        }
        self.end_turn(end, out);
        self.next_queued(out);
    }

    fn item_started(&mut self, item: &Value, out: &mut Out) {
        let Some(id) = text(item, "id") else { return };
        let Some(kind) = text(item, "type") else {
            return;
        };
        if kind == "fileChange" {
            self.changes
                .insert(id.to_owned(), change_files(item, &self.cwd));
        }
        if let Some((activity, added, removed)) = tool_of(kind, item, &self.cwd)
            && self.tools.insert(id.to_owned())
        {
            out.emit(AgentEvent::ToolStarted(ToolCall {
                id: id.to_owned(),
                activity,
                status: ToolStatus::Running,
                added,
                removed,
            }));
        }
    }

    fn item_completed(&mut self, item: &Value, out: &mut Out) {
        let Some(id) = text(item, "id") else { return };
        let Some(kind) = text(item, "type") else {
            return;
        };
        match kind {
            "agentMessage" => {
                if self.streamed.contains(id) {
                    if self.open_text.as_deref() == Some(id) {
                        self.open_text = None;
                        out.emit(AgentEvent::TextEnd);
                    }
                } else if let Some(t) = text(item, "text").filter(|t| !t.is_empty()) {
                    out.emit(AgentEvent::TextDelta(t.to_owned()));
                    out.emit(AgentEvent::TextEnd);
                }
            }
            "userMessage" | "reasoning" | "plan" | "hookPrompt" | "functionCallOutput"
            | "contextCompaction" | "enteredReviewMode" | "exitedReviewMode" | "sleep"
            | "subAgentActivity" | "imageGeneration" => {}
            _ => {
                if !self.tools.contains(id) {
                    self.item_started(item, out);
                }
                if self.tools.remove(id) {
                    let ok = match kind {
                        "commandExecution" => {
                            text(item, "status") == Some("completed")
                                && item.get("exitCode").and_then(Value::as_i64).unwrap_or(0) == 0
                        }
                        "dynamicToolCall" => {
                            item.get("success").and_then(Value::as_bool) != Some(false)
                                && text(item, "status") != Some("failed")
                        }
                        _ => matches!(text(item, "status"), Some("completed") | None),
                    };
                    let (added, removed) = match (ok, kind) {
                        (true, "fileChange") => {
                            let (a, r) = change_counts(item);
                            (Some(a), Some(r))
                        }
                        _ => (None, None),
                    };
                    out.emit(AgentEvent::ToolFinished {
                        id: id.to_owned(),
                        status: if ok {
                            ToolStatus::Done
                        } else {
                            ToolStatus::Failed
                        },
                        added,
                        removed,
                    });
                }
            }
        }
    }
}

fn id_key(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_owned)
}

impl Protocol for Codex {
    fn start(&mut self, out: &mut Out) {
        let info = json!({"name": "apex", "title": "Apex", "version": env!("CARGO_PKG_VERSION")});
        self.request(
            Req::Initialize,
            "initialize",
            json!({"clientInfo": info, "capabilities": null}),
            out,
        );
    }

    fn line(&mut self, v: Value, out: &mut Out) {
        match (v.get("method"), v.get("id")) {
            (Some(_), Some(_)) => self.server_request(&v, out),
            (Some(_), None) => self.notification(&v, out),
            (None, Some(_)) => self.response(&v, out),
            (None, None) => {}
        }
    }

    fn send(&mut self, t: String, out: &mut Out) {
        if let Some(reason) = &self.failed {
            out.emit(AgentEvent::TurnEnded(TurnEnd::Failed(reason.clone())));
        } else if self.thread.is_none() {
            self.queue.push_back(t);
        } else if let (Some(thread), Some(turn)) = (self.thread.clone(), self.turn.clone()) {
            let params = json!({"threadId": thread, "expectedTurnId": turn,
                "input": [{"type": "text", "text": t, "text_elements": []}]});
            self.request(Req::Steer(t), "turn/steer", params, out);
        } else if self.starting {
            // The turn id is not known yet, so it cannot be steered.
            self.queue.push_back(t);
        } else {
            self.start_turn(t, out);
        }
    }

    fn answer(
        &mut self,
        id: &RequestId,
        decision: PermissionDecision,
        out: &mut Out,
    ) -> Result<()> {
        let a = self
            .approvals
            .remove(&id.0)
            .ok_or_else(|| Error::Invalid("no such permission request".into()))?;
        let session = decision == PermissionDecision::AllowForSession;
        let result = match (&a.kind, decision) {
            (
                Kind::Permissions(wanted),
                PermissionDecision::Allow | PermissionDecision::AllowForSession,
            ) => {
                let granted: serde_json::Map<String, Value> = wanted
                    .as_object()
                    .map(|m| {
                        m.iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                json!({"permissions": granted, "scope": if session { "session" } else { "turn" }})
            }
            (Kind::Permissions(_), PermissionDecision::Deny) => {
                json!({"permissions": {}, "scope": "turn"})
            }
            (_, PermissionDecision::Deny) => json!({"decision": "decline"}),
            (_, _) => {
                // "Remember" is only offered when the provider lists it; amendments are never
                // used because they are saved to disk.
                let offered = a.available.is_empty()
                    || a.available
                        .iter()
                        .any(|d| d.as_str() == Some("acceptForSession"));
                json!({"decision": if session && offered { "acceptForSession" } else { "accept" }})
            }
        };
        out.write(json!({"id": a.id, "result": result}));
        Ok(())
    }

    fn interrupt(&mut self, out: &mut Out) {
        match (self.thread.clone(), self.turn.clone()) {
            (Some(thread), Some(turn)) => {
                self.request(
                    Req::Interrupt,
                    "turn/interrupt",
                    json!({"threadId": thread, "turnId": turn}),
                    out,
                );
            }
            _ if self.starting => self.want_interrupt = true,
            _ => {}
        }
    }

    fn gone(&mut self, why: Gone, out: &mut Out) {
        let end = match why {
            Gone::Exited(reason) => TurnEnd::Failed(reason),
            Gone::Shutdown => TurnEnd::Interrupted,
        };
        for _ in self.queue.drain(..) {
            out.emit(AgentEvent::TurnEnded(end.clone()));
        }
        self.end_turn(end, out);
    }
}

// --------------------------------------------------------------------------- tools

/// `/usr/bin/bash -lc 'cmd'` is how Codex shows a command; the user wants `cmd`.
pub(crate) fn strip_shell(command: &str) -> &str {
    let mut parts = command.splitn(3, ' ');
    let (Some(shell), Some(flag), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return command;
    };
    let name = shell.rsplit('/').next().unwrap_or(shell);
    if !matches!(name, "bash" | "sh" | "zsh" | "fish" | "dash")
        || !matches!(flag, "-c" | "-lc" | "-ic" | "-lic")
    {
        return command;
    }
    let rest = rest.trim();
    for q in ['\'', '"'] {
        if rest.len() >= 2
            && rest.starts_with(q)
            && rest.ends_with(q)
            && let Some(inner) = rest.get(1..rest.len() - 1)
        {
            return inner;
        }
    }
    rest
}

fn tool_of(
    kind: &str,
    item: &Value,
    cwd: &std::path::Path,
) -> Option<(Activity, Option<u32>, Option<u32>)> {
    let make = |kind, target: String| Activity { kind, target };
    Some(match kind {
        "commandExecution" => (
            make(
                ActivityKind::Command,
                short(strip_shell(text(item, "command").unwrap_or("")), 80),
            ),
            None,
            None,
        ),
        "fileChange" => {
            let (a, r) = change_counts(item);
            (
                make(ActivityKind::Edit, files_target(&change_files(item, cwd))),
                Some(a),
                Some(r),
            )
        }
        "mcpToolCall" => (
            make(
                ActivityKind::Other,
                format!(
                    "{}/{}",
                    text(item, "server").unwrap_or("mcp"),
                    text(item, "tool").unwrap_or("")
                ),
            ),
            None,
            None,
        ),
        "dynamicToolCall" => (
            make(
                ActivityKind::Other,
                text(item, "tool").unwrap_or("tool").to_owned(),
            ),
            None,
            None,
        ),
        "collabAgentToolCall" => (make(ActivityKind::Other, "agent".into()), None, None),
        "webSearch" => (
            make(
                ActivityKind::Web,
                short(text(item, "query").unwrap_or(""), 80),
            ),
            None,
            None,
        ),
        "imageView" => (
            make(
                ActivityKind::Read,
                rel(text(item, "path").unwrap_or(""), cwd),
            ),
            None,
            None,
        ),
        _ => return None,
    })
}

fn change_files(item: &Value, cwd: &std::path::Path) -> Vec<String> {
    item.get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| text(c, "path"))
        .map(|p| rel(p, cwd))
        .collect()
}

fn files_target(files: &[String]) -> String {
    match files {
        [] => "files".into(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

/// Added and removed lines over all files of a `fileChange` item. `add` and `delete` carry the
/// whole content; `update` carries a unified diff.
fn change_counts(item: &Value) -> (u32, u32) {
    let (mut added, mut removed) = (0u32, 0u32);
    for c in item
        .get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let diff = text(c, "diff").unwrap_or("");
        match c.pointer("/kind/type").and_then(Value::as_str) {
            Some("add") => added = added.saturating_add(count_lines(diff)),
            Some("delete") => removed = removed.saturating_add(count_lines(diff)),
            _ => {
                for line in diff.lines() {
                    if line.starts_with('+') && !line.starts_with("+++") {
                        added = added.saturating_add(1);
                    } else if line.starts_with('-') && !line.starts_with("---") {
                        removed = removed.saturating_add(1);
                    }
                }
            }
        }
    }
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentEnv;

    const WRITE: &str = include_str!("../../tests/fixtures/codex_write_with_approval.jsonl");
    const INTERRUPT: &str = include_str!("../../tests/fixtures/codex_interrupt.jsonl");

    fn cfg(access: Access) -> SessionConfig {
        SessionConfig {
            program: "codex".into(),
            cwd: "/work/project".into(),
            env: AgentEnv::default(),
            model: "gpt".into(),
            effort: Some("high".into()),
            access,
            resume: None,
            append_system_prompt: None,
            raw_sink: None,
        }
    }

    #[test]
    fn only_sandboxed_commands_get_the_git_settings_as_flags() {
        let vars = vec![
            ("OTHER".to_owned(), "x".to_owned()),
            ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
            ("GIT_CONFIG_VALUE_0".to_owned(), "a \"b\"".to_owned()),
        ];
        let mut sandboxed = cfg(Access::Sandboxed);
        sandboxed.env.vars = vars.clone();
        assert_eq!(
            args(&sandboxed),
            [
                "app-server",
                "-c",
                r#"shell_environment_policy.set.GIT_CONFIG_COUNT="1""#,
                "-c",
                r#"shell_environment_policy.set.GIT_CONFIG_VALUE_0="a \"b\"""#,
            ]
        );
        let mut ask = cfg(Access::Ask);
        ask.env.vars = vars;
        assert_eq!(args(&ask), ["app-server"]);
    }

    fn lines(src: &str) -> Vec<Value> {
        src.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// A machine past its handshake, built from the recorded `thread/start` result.
    fn ready(src: &str, access: Access) -> (Codex, Out) {
        let mut p = Codex::new(&cfg(access));
        let mut out = Out::default();
        p.start(&mut out);
        p.line(serde_json::json!({"id": 1, "result": {}}), &mut out);
        let thread = lines(src)
            .into_iter()
            .find(|v| v.pointer("/result/thread").is_some())
            .unwrap();
        p.line(
            serde_json::json!({"id": 2, "result": thread["result"]}),
            &mut out,
        );
        (p, out)
    }

    /// The server's side of a recording: notifications and requests, not the responses.
    fn server_lines(src: &str) -> Vec<Value> {
        lines(src)
            .into_iter()
            .filter(|v| v.get("method").is_some())
            .collect()
    }

    #[test]
    fn the_handshake_logs_in_with_a_key_then_opens_the_thread() {
        let mut c = cfg(Access::Ask);
        c.env.api_key = Some(crate::agent::Secret::new("sk-x"));
        c.resume = Some("t-1".into());
        c.append_system_prompt = Some("be brief".into());
        let mut p = Codex::new(&c);
        let mut out = Out::default();
        p.start(&mut out);
        p.line(serde_json::json!({"id": 1, "result": {}}), &mut out);
        p.line(serde_json::json!({"id": 2, "result": {}}), &mut out);
        let methods: Vec<&str> = out
            .writes
            .iter()
            .filter_map(|w| w["method"].as_str())
            .collect();
        assert_eq!(
            methods,
            [
                "initialize",
                "initialized",
                "account/login/start",
                "thread/resume"
            ]
        );
        let thread = &out.writes[3]["params"];
        assert_eq!(thread["threadId"], "t-1");
        assert_eq!(
            (
                thread["approvalPolicy"].as_str(),
                thread["sandbox"].as_str()
            ),
            (Some("on-request"), Some("read-only"))
        );
        assert_eq!(thread["developerInstructions"], "be brief");
    }

    #[test]
    fn the_recorded_approval_turn_maps_to_events() {
        let (mut p, mut out) = ready(WRITE, Access::Ask);
        p.send("go".into(), &mut out);
        assert_eq!(
            out.writes.last().unwrap()["params"]["sandboxPolicy"]["type"],
            "readOnly"
        );
        out.events.clear();
        for v in server_lines(WRITE) {
            p.line(v, &mut out);
        }
        let ev = &out.events;
        let started = ev
            .iter()
            .find_map(|e| {
                if let AgentEvent::ToolStarted(c) = e {
                    Some(c)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(
            started.activity.target, "printf hi > a.txt",
            "the bash wrapper is gone"
        );
        let asks: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, AgentEvent::Permission { .. }))
            .collect();
        assert_eq!(
            asks.len(),
            2,
            "the command and its retry outside the sandbox"
        );
        assert!(ev.contains(&AgentEvent::ToolFinished {
            id: started.id.clone(),
            status: ToolStatus::Done,
            added: None,
            removed: None
        }));
        let text: String = ev
            .iter()
            .filter_map(|e| {
                if let AgentEvent::TextDelta(t) = e {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            text,
            "I\u{2019}ll create `a.txt` in the current folder.\ndone"
        );
        assert_eq!(ev.iter().filter(|e| **e == AgentEvent::TextEnd).count(), 2);
        assert_eq!(ev.last(), Some(&AgentEvent::TurnEnded(TurnEnd::Completed)));
        assert!(!ev.iter().any(|e| matches!(e, AgentEvent::Limit { .. })));
    }

    #[test]
    fn the_recorded_interrupt_fails_the_running_command_and_counts_file_lines() {
        let (mut p, mut out) = ready(INTERRUPT, Access::Sandboxed);
        p.send("go".into(), &mut out);
        out.events.clear();
        for v in server_lines(INTERRUPT) {
            p.line(v, &mut out);
        }
        let ev = &out.events;
        let edit = ev.iter().find_map(|e| match e {
            AgentEvent::ToolStarted(c) if c.activity.kind == ActivityKind::Edit => Some(c),
            _ => None,
        });
        assert_eq!(
            edit.map(|c| (c.activity.target.as_str(), c.added)),
            Some(("b.txt", Some(1)))
        );
        assert!(ev.iter().any(|e| matches!(
            e,
            AgentEvent::ToolFinished {
                status: ToolStatus::Done,
                added: Some(1),
                removed: Some(0),
                ..
            }
        )));
        let n = ev.len();
        assert!(
            matches!(
                &ev[n - 2],
                AgentEvent::ToolFinished {
                    status: ToolStatus::Failed,
                    ..
                }
            ),
            "the sleep never finished: {:?}",
            &ev[n - 2..]
        );
        assert_eq!(ev[n - 1], AgentEvent::TurnEnded(TurnEnd::Interrupted));
    }

    #[test]
    fn answers_match_the_request_kind() {
        let (mut p, mut out) = ready(WRITE, Access::Ask);
        p.send("go".into(), &mut out);
        let req = |id: i64, method: &str, extra: Value| {
            let mut params = serde_json::json!({"threadId": "x", "itemId": "i", "command": "ls"});
            params
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::json!({"method": method, "id": id, "params": params})
        };
        p.line(
            req(
                10,
                "item/commandExecution/requestApproval",
                serde_json::json!({"availableDecisions": ["accept", "acceptForSession", "cancel"]}),
            ),
            &mut out,
        );
        p.line(
            req(11, "item/fileChange/requestApproval", serde_json::json!({})),
            &mut out,
        );
        p.line(req(12, "item/permissions/requestApproval", serde_json::json!({"permissions": {"network": {"enabled": true}, "fileSystem": null}, "reason": "net"})), &mut out);
        p.line(req(13, "item/tool/call", serde_json::json!({})), &mut out);
        let mut sent = Out::default();
        p.answer(
            &RequestId("10".into()),
            PermissionDecision::AllowForSession,
            &mut sent,
        )
        .unwrap();
        p.answer(&RequestId("11".into()), PermissionDecision::Deny, &mut sent)
            .unwrap();
        p.answer(
            &RequestId("12".into()),
            PermissionDecision::AllowForSession,
            &mut sent,
        )
        .unwrap();
        assert_eq!(
            sent.writes[0],
            serde_json::json!({"id": 10, "result": {"decision": "acceptForSession"}})
        );
        assert_eq!(
            sent.writes[1],
            serde_json::json!({"id": 11, "result": {"decision": "decline"}})
        );
        assert_eq!(
            sent.writes[2],
            serde_json::json!({"id": 12, "result": {"permissions": {"network": {"enabled": true}}, "scope": "session"}})
        );
        let refused = out.writes.iter().find(|w| w["id"] == 13).unwrap();
        assert!(
            refused["error"]["message"]
                .as_str()
                .unwrap()
                .contains("plain text"),
            "unsupported requests get an error, not silence"
        );
        assert!(
            p.answer(
                &RequestId("99".into()),
                PermissionDecision::Allow,
                &mut sent
            )
            .is_err()
        );
    }

    #[test]
    fn limits_use_the_full_window_and_clear_when_usable() {
        let (mut p, mut out) = ready(WRITE, Access::Ask);
        p.send("go".into(), &mut out);
        out.events.clear();
        let update = |primary: i64, reached: Value| {
            serde_json::json!({"method": "account/rateLimits/updated", "params": {"rateLimits": {
            "primary": {"usedPercent": primary, "resetsAt": 1_900_000_000}, "secondary": {"usedPercent": 10, "resetsAt": 1_950_000_000},
            "rateLimitReachedType": reached}}})
        };
        p.line(
            update(100, serde_json::json!("rate_limit_reached")),
            &mut out,
        );
        p.line(
            update(100, serde_json::json!("rate_limit_reached")),
            &mut out,
        );
        p.line(update(5, Value::Null), &mut out);
        assert_eq!(
            out.events,
            [
                AgentEvent::Limit {
                    resets_at: Some(1_900_000_000_000)
                },
                AgentEvent::LimitCleared
            ]
        );
    }

    #[test]
    fn strip_shell_and_short_cut_on_char_boundaries() {
        assert_eq!(
            strip_shell("/usr/bin/bash -lc 'printf hi > a.txt'"),
            "printf hi > a.txt"
        );
        assert_eq!(strip_shell("sh -c \"ls -la\""), "ls -la");
        assert_eq!(strip_shell("cargo test"), "cargo test");
        let long = "é".repeat(100);
        let s = short(&long, 10);
        assert_eq!(s.chars().count(), 11);
        assert!(s.ends_with('…'));
        assert_eq!(short("a\nb", 80), "a…");
    }
}
