//! Claude Code: `claude -p --input-format stream-json --output-format stream-json`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Value, json};

use super::io::{Gone, Host, Out, Protocol, count_lines, rel, set, short, text};
use super::{Access, AgentEvent, SessionConfig, TurnEnd};
use crate::error::{Error, Result};
use crate::model::{Activity, ActivityKind, PermissionDecision, RequestId, ToolCall, ToolStatus};

const READ_ONLY_TOOLS: [&str; 5] = ["Read", "Grep", "Glob", "WebSearch", "WebFetch"];
/// Tools that need no answer in ReadOnly: they only read the web.
const NO_ASK_TOOLS: [&str; 2] = ["WebSearch", "WebFetch"];
/// Tools the app cannot host: they change modes, worktrees or schedules behind its back, or
/// notify outside it. `AskUserQuestion` is denied at request time with a message instead.
const DISALLOWED_TOOLS: [&str; 13] = [
    "EnterPlanMode",
    "ExitPlanMode",
    "EnterWorktree",
    "ExitWorktree",
    "CronCreate",
    "CronDelete",
    "CronList",
    "ScheduleWakeup",
    "PushNotification",
    "RemoteTrigger",
    "SendToProject",
    "SendToProjectContext",
    "SavePlugin",
];
/// Agents never push or talk to GitHub: the core does that.
/// A Bash rule is not a security boundary: it matches the command text, so `/usr/bin/git
/// push` or `sh -c '...'` get past it. Deny rules do see through compound commands, leading
/// environment assignments and wrappers such as `timeout`, so these are a first line; the
/// sandbox blocks the git hosts, and the engine checks the default branch after each stage.
/// Syntax from the Claude Code permissions reference: `*` may sit anywhere and a trailing
/// ` *` also matches the bare command, but only when it is the rule's only wildcard. That is
/// why `git * push *` (`git -C . push -f`) is not enough for `git -C . push`, which needs
/// `git * push`. `:*` is only the legacy spelling of a trailing ` *`, so it is not repeated.
const DENY_RULES: [&str; 5] = [
    "Bash(git push *)",
    "Bash(git * push *)",
    "Bash(git * push)",
    "Bash(env git *)",
    "Bash(gh *)",
];
/// Hosts a sandboxed command may never reach: pushing and pull requests are the core's job.
const GIT_HOSTS: [&str; 8] = [
    "github.com",
    "*.github.com",
    "gitlab.com",
    "*.gitlab.com",
    "bitbucket.org",
    "*.bitbucket.org",
    "codeberg.org",
    "*.codeberg.org",
];
const SOCKET_DIRS: [&str; 5] = ["docker.sock", "user", "dbus", "containerd", "podman"];
const ASK_USER_DENIAL: &str = "This app cannot show interactive questions. Ask the user in plain text and wait for the reply.";

pub(crate) fn args(c: &SessionConfig, host: &Host) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
        "--model",
    ]
    .map(String::from)
    .into();
    a.push(c.model.clone());
    let mut flag = |name: &str, value: String| {
        a.push(name.to_owned());
        a.push(value);
    };
    if let Some(effort) = &c.effort {
        flag("--effort", effort.clone());
    }
    if let Some(id) = &c.resume {
        flag("--resume", id.clone());
    }
    if let Some(prompt) = &c.append_system_prompt {
        flag("--append-system-prompt", prompt.clone());
    }
    let mode = match c.access {
        Access::ReadOnly | Access::Ask => "default",
        Access::AutoEdit | Access::Sandboxed => "acceptEdits",
    };
    flag("--permission-mode", mode.to_owned());
    let denied: Vec<&str> = DISALLOWED_TOOLS
        .iter()
        .chain(&DENY_RULES)
        .copied()
        .collect();
    flag("--disallowedTools", denied.join(","));
    match c.access {
        Access::ReadOnly => {
            flag("--tools", READ_ONLY_TOOLS.join(","));
            flag("--settings", json!({"disableAllHooks": true}).to_string());
            a.push("--strict-mcp-config".into());
        }
        Access::Sandboxed => flag("--settings", sandbox_settings(host).to_string()),
        Access::Ask | Access::AutoEdit => {}
    }
    a
}

fn sandbox_settings(host: &Host) -> Value {
    let mut sandbox = json!({
        "enabled": true,
        "autoAllowBashIfSandboxed": true,
        // Never let a blocked command retry outside the sandbox: that would skip the
        // network rules below.
        "allowUnsandboxedCommands": false,
        "network": {"deniedDomains": GIT_HOSTS},
    });
    if host.restricts_userns {
        // Without this every sandboxed command fails on such kernels. It exposes the sockets
        // below, so they are hidden from reads.
        let mut deny: Vec<String> = SOCKET_DIRS.iter().map(|n| format!("/run/{n}")).collect();
        if !host.var_run_is_link {
            deny.extend(SOCKET_DIRS.iter().map(|n| format!("/var/run/{n}")));
        }
        set(
            &mut sandbox,
            "network",
            json!({"allowAllUnixSockets": true, "deniedDomains": GIT_HOSTS}),
        );
        set(&mut sandbox, "filesystem", json!({"denyRead": deny}));
    }
    json!({"sandbox": sandbox})
}

struct Pending {
    input: Value,
    suggestions: Vec<Value>,
}

pub(crate) struct Claude {
    cwd: PathBuf,
    access: Access,
    session: Option<String>,
    /// Turns still to end: set by each `result` from what Claude says is queued, raised by a
    /// `system/init` nobody expected (a message that arrived after the result was produced).
    /// A message sent mid-turn is folded into the running turn and adds nothing.
    open: u32,
    /// uuids of messages written whose replay (`--replay-user-messages`) was not read yet.
    pending: Vec<String>,
    /// Claude has echoed at least one of our messages, so `pending` can be trusted.
    replays: bool,
    interrupted: bool,
    limited: bool,
    limit_sent: bool,
    requests: u32,
    unknown: HashSet<String>,
    /// Message ids whose text arrived as deltas; their final `assistant` text is a repeat.
    streamed: HashSet<String>,
    message: Option<String>,
    text_block: Option<u64>,
    /// Running tools and the line counts the input promised.
    tools: HashMap<String, (Option<u32>, Option<u32>)>,
    permissions: HashMap<String, Pending>,
}

impl Claude {
    pub fn new(c: &SessionConfig) -> Self {
        Self {
            cwd: c.cwd.clone(),
            access: c.access,
            session: None,
            open: 0,
            pending: Vec::new(),
            replays: false,
            interrupted: false,
            limited: false,
            limit_sent: false,
            requests: 0,
            unknown: HashSet::new(),
            streamed: HashSet::new(),
            message: None,
            text_block: None,
            tools: HashMap::new(),
            permissions: HashMap::new(),
        }
    }

    fn unknown(&mut self, name: String) {
        if self.unknown.insert(name.clone()) {
            tracing::warn!(event = %name, "unknown claude event skipped");
        }
    }

    fn stream_event(&mut self, v: &Value, out: &mut Out) {
        let Some(e) = v.get("event") else { return };
        let index = e.get("index").and_then(Value::as_u64);
        match text(e, "type") {
            Some("message_start") => {
                self.message = e
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            Some("content_block_delta") => {
                if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta")
                    && let Some(t) = e.pointer("/delta/text").and_then(Value::as_str)
                {
                    if let Some(id) = &self.message {
                        self.streamed.insert(id.clone());
                    }
                    self.text_block = index;
                    out.emit(AgentEvent::TextDelta(t.to_owned()));
                }
            }
            Some("content_block_stop") => {
                if self.text_block.is_some() && self.text_block == index {
                    self.close_text(out);
                }
            }
            Some("message_stop") => self.close_text(out),
            Some("content_block_start" | "message_delta") => {}
            Some(other) => self.unknown(format!("stream_event/{other}")),
            None => {}
        }
    }

    fn close_text(&mut self, out: &mut Out) {
        if self.text_block.take().is_some() {
            out.emit(AgentEvent::TextEnd);
        }
    }

    fn assistant(&mut self, v: &Value, out: &mut Out) {
        let id = v
            .pointer("/message/id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let streamed = self.streamed.contains(id);
        let blocks = v.pointer("/message/content").and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            match text(block, "type") {
                Some("text") if !streamed => {
                    if let Some(t) = text(block, "text").filter(|t| !t.is_empty()) {
                        out.emit(AgentEvent::TextDelta(t.to_owned()));
                        out.emit(AgentEvent::TextEnd);
                    }
                }
                Some("tool_use") => {
                    let (Some(tool), Some(name)) = (text(block, "id"), text(block, "name")) else {
                        continue;
                    };
                    if self.tools.contains_key(tool) {
                        continue;
                    }
                    let input = block.get("input").unwrap_or(&Value::Null);
                    let (activity, added, removed) = activity(name, input, &self.cwd);
                    self.tools.insert(tool.to_owned(), (added, removed));
                    out.emit(AgentEvent::ToolStarted(ToolCall {
                        id: tool.to_owned(),
                        activity,
                        status: ToolStatus::Running,
                        added,
                        removed,
                    }));
                }
                _ => {}
            }
        }
        if text(v, "error") == Some("rate_limit") {
            self.limit(None, out);
        }
    }

    fn user(&mut self, v: &Value, out: &mut Out) {
        if let Some(uuid) = text(v, "uuid")
            && let Some(at) = self.pending.iter().position(|p| p == uuid)
        {
            self.pending.remove(at);
            self.replays = true;
        }
        let blocks = v.pointer("/message/content").and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            if text(block, "type") != Some("tool_result") {
                continue;
            }
            let Some(id) = text(block, "tool_use_id") else {
                continue;
            };
            let counts = self.tools.remove(id);
            let is_error = block.get("is_error").and_then(Value::as_bool) == Some(true);
            let (status, added, removed) = if is_error {
                (ToolStatus::Failed, None, None)
            } else {
                let (a, r) = patch_counts(v)
                    .map_or_else(|| counts.unwrap_or_default(), |(a, r)| (Some(a), Some(r)));
                (ToolStatus::Done, a, r)
            };
            out.emit(AgentEvent::ToolFinished {
                id: id.to_owned(),
                status,
                added,
                removed,
            });
        }
    }

    fn limit(&mut self, resets_at: Option<i64>, out: &mut Out) {
        self.limited = true;
        if !self.limit_sent {
            self.limit_sent = true;
            out.emit(AgentEvent::Limit { resets_at });
        }
    }

    fn rate_limit(&mut self, v: &Value, out: &mut Out) {
        let Some(info) = v.get("rate_limit_info") else {
            return;
        };
        match text(info, "status") {
            Some("rejected") => {
                let at = info.get("resetsAt").and_then(Value::as_i64);
                self.limit(at.map(|s| s.saturating_mul(1000)), out);
            }
            Some(s) if s.starts_with("allowed") && self.limited => {
                self.limited = false;
                out.emit(AgentEvent::LimitCleared);
            }
            _ => {}
        }
    }

    /// Ends the open turn: tools without a result fail, text closes, then `TurnEnded`.
    fn end_turn(&mut self, end: TurnEnd, out: &mut Out) {
        self.close_text(out);
        for (id, _) in self.tools.drain() {
            out.emit(AgentEvent::ToolFinished {
                id,
                status: ToolStatus::Failed,
                added: None,
                removed: None,
            });
        }
        self.permissions.clear();
        self.streamed.clear();
        self.message = None;
        self.interrupted = false;
        self.limit_sent = false;
        if self.open > 0 {
            out.emit(AgentEvent::TurnEnded(end));
        }
    }

    fn result(&mut self, v: &Value, out: &mut Out) {
        let is_error = v.get("is_error").and_then(Value::as_bool) == Some(true);
        let aborted = text(v, "terminal_reason").is_some_and(|r| r.starts_with("aborted"));
        let end = if !is_error {
            TurnEnd::Completed
        } else if aborted || (self.interrupted && !self.limit_sent) {
            TurnEnd::Interrupted
        } else {
            let message = text(v, "result").filter(|m| !m.is_empty()).map_or_else(
                || {
                    let errors = v.get("errors").and_then(Value::as_array);
                    let joined = errors
                        .map(|e| {
                            e.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .unwrap_or_default();
                    if joined.is_empty() {
                        text(v, "subtype").unwrap_or("error").to_owned()
                    } else {
                        joined
                    }
                },
                str::to_owned,
            );
            TurnEnd::Failed(message)
        };
        self.end_turn(end, out);
        // Messages Claude folded into this turn were replayed before the result and have no
        // turn of their own. One it has not replayed yet (sent while this result was in flight)
        // starts a new turn, which `queued_turn_count` does not count.
        let queued = v
            .get("queued_turn_count")
            .and_then(Value::as_u64)
            .map_or(0, |q| u32::try_from(q).unwrap_or(u32::MAX));
        let unseen = u32::try_from(self.pending.len()).unwrap_or(u32::MAX);
        self.open = if self.replays && unseen > 0 {
            queued.max(1).min(unseen)
        } else {
            self.pending.clear();
            queued
        };
    }

    fn control_request(&mut self, v: &Value, out: &mut Out) {
        let id = text(v, "request_id").unwrap_or("").to_owned();
        let Some(req) = v.get("request") else { return };
        if text(req, "subtype") != Some("can_use_tool") {
            // Not hosted here. An answer keeps Claude from waiting for ever.
            out.write(json!({"type": "control_response", "response": {
                "subtype": "error", "request_id": id, "error": "not supported by this host"}}));
            return;
        }
        let tool = text(req, "tool_name").unwrap_or("");
        let input = req.get("input").cloned().unwrap_or(Value::Null);
        if tool == "AskUserQuestion" {
            out.write(reply(
                &id,
                json!({"behavior": "deny", "message": ASK_USER_DENIAL}),
            ));
        } else if self.access == Access::ReadOnly && !READ_ONLY_TOOLS.contains(&tool) {
            out.write(reply(
                &id,
                json!({"behavior": "deny", "message": "This conversation is read-only."}),
            ));
        } else if self.access == Access::ReadOnly && NO_ASK_TOOLS.contains(&tool) {
            out.write(reply(
                &id,
                json!({"behavior": "allow", "updatedInput": input}),
            ));
        } else {
            let (activity, ..) = activity(tool, &input, &self.cwd);
            let suggestions = req
                .get("permission_suggestions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            out.emit(AgentEvent::Permission {
                id: RequestId(id.clone()),
                activity,
                detail: detail(tool, &input, &self.cwd),
            });
            self.permissions.insert(id, Pending { input, suggestions });
        }
    }
}

fn reply(request_id: &str, body: Value) -> Value {
    json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request_id, "response": body}})
}

impl Protocol for Claude {
    fn line(&mut self, v: Value, out: &mut Out) {
        let sub = v.get("parent_tool_use_id").is_some_and(|p| !p.is_null());
        match text(&v, "type") {
            Some("system") => {
                if text(&v, "subtype") == Some("init") {
                    // A turn started that no result accounted for: the race the replay did not
                    // settle. It will end with a result of its own.
                    self.open = self.open.max(1);
                    if let Some(id) = text(&v, "session_id")
                        && self.session.as_deref() != Some(id)
                    {
                        self.session = Some(id.to_owned());
                        out.emit(AgentEvent::SessionStarted {
                            session_id: id.to_owned(),
                        });
                    }
                }
            }
            Some("stream_event") if !sub => self.stream_event(&v, out),
            Some("assistant") if !sub => self.assistant(&v, out),
            Some("user") if !sub => self.user(&v, out),
            Some("stream_event" | "assistant" | "user") => {}
            Some("result") => self.result(&v, out),
            Some("rate_limit_event") => self.rate_limit(&v, out),
            Some("control_request") => self.control_request(&v, out),
            Some("control_cancel_request") => {
                let id = text(&v, "request_id").unwrap_or("");
                if self.permissions.remove(id).is_some() {
                    out.emit(AgentEvent::PermissionCancelled {
                        id: RequestId(id.to_owned()),
                    });
                }
            }
            Some("control_response" | "keep_alive") => {}
            Some(other) => self.unknown(other.to_owned()),
            None => {}
        }
    }

    fn send(&mut self, t: String, out: &mut Out) {
        // On an idle session this starts a turn; on a busy one Claude folds it into the
        // running turn, so only the idle case adds an open turn.
        if self.open == 0 {
            self.open = 1;
        }
        let uuid = uuid::Uuid::new_v4().to_string();
        self.pending.push(uuid.clone());
        out.write(json!({"type": "user", "uuid": uuid, "message": {
            "role": "user", "content": [{"type": "text", "text": t}]}}));
    }

    fn answer(
        &mut self,
        id: &RequestId,
        decision: PermissionDecision,
        out: &mut Out,
    ) -> Result<()> {
        let pending = self
            .permissions
            .remove(&id.0)
            .ok_or_else(|| Error::Invalid("no such permission request".into()))?;
        let body = match decision {
            PermissionDecision::Deny => {
                json!({"behavior": "deny", "message": "The user declined this action."})
            }
            PermissionDecision::Allow => {
                json!({"behavior": "allow", "updatedInput": pending.input})
            }
            PermissionDecision::AllowForSession => {
                // Only suggestions that last for this session; the others would be saved to disk.
                let session: Vec<&Value> = pending
                    .suggestions
                    .iter()
                    .filter(|s| text(s, "destination") == Some("session"))
                    .collect();
                let mut body = json!({"behavior": "allow", "updatedInput": pending.input});
                if !session.is_empty() {
                    set(&mut body, "updatedPermissions", json!(session));
                }
                body
            }
        };
        out.write(reply(&id.0, body));
        Ok(())
    }

    fn interrupt(&mut self, out: &mut Out) {
        if self.open == 0 {
            return;
        }
        self.interrupted = true;
        self.requests += 1;
        out.write(
            json!({"type": "control_request", "request_id": format!("apex-int-{}", self.requests),
            "request": {"subtype": "interrupt"}}),
        );
    }

    fn gone(&mut self, why: Gone, out: &mut Out) {
        let end = match why {
            Gone::Exited(reason) => TurnEnd::Failed(reason),
            Gone::Shutdown => TurnEnd::Interrupted,
        };
        self.end_turn(end, out);
        self.open = 0;
        self.pending.clear();
    }
}

// --------------------------------------------------------------------------- tools

fn str_of<'a>(input: &'a Value, key: &str) -> &'a str {
    text(input, key).unwrap_or("")
}

/// What the tool does, in the UI's terms, and the lines it adds and removes when it edits.
fn activity(
    name: &str,
    input: &Value,
    cwd: &std::path::Path,
) -> (Activity, Option<u32>, Option<u32>) {
    let file = || rel(str_of(input, "file_path"), cwd);
    let make = |kind, target: String| Activity { kind, target };
    match name {
        "Read" => (make(ActivityKind::Read, file()), None, None),
        "Grep" | "Glob" => (
            make(ActivityKind::Search, short(str_of(input, "pattern"), 80)),
            None,
            None,
        ),
        "ToolSearch" => (
            make(ActivityKind::Search, short(str_of(input, "query"), 80)),
            None,
            None,
        ),
        "Bash" => (
            make(ActivityKind::Command, short(str_of(input, "command"), 80)),
            None,
            None,
        ),
        "WebSearch" => (
            make(ActivityKind::Web, short(str_of(input, "query"), 80)),
            None,
            None,
        ),
        "WebFetch" => (
            make(ActivityKind::Web, short(str_of(input, "url"), 80)),
            None,
            None,
        ),
        "Write" => (
            make(ActivityKind::Edit, file()),
            Some(count_lines(str_of(input, "content"))),
            None,
        ),
        "Edit" => (
            make(ActivityKind::Edit, file()),
            Some(count_lines(str_of(input, "new_string"))),
            Some(count_lines(str_of(input, "old_string"))),
        ),
        "MultiEdit" => {
            let edits = input.get("edits").and_then(Value::as_array);
            let sum = |key: &str| {
                edits
                    .into_iter()
                    .flatten()
                    .map(|e| count_lines(str_of(e, key)))
                    .sum::<u32>()
            };
            (
                make(ActivityKind::Edit, file()),
                Some(sum("new_string")),
                Some(sum("old_string")),
            )
        }
        "NotebookEdit" => (
            make(ActivityKind::Edit, rel(str_of(input, "notebook_path"), cwd)),
            None,
            None,
        ),
        other => (make(ActivityKind::Other, other.to_owned()), None, None),
    }
}

fn detail(tool: &str, input: &Value, cwd: &std::path::Path) -> String {
    match tool {
        "Bash" => str_of(input, "command").to_owned(),
        "Write" | "Edit" | "MultiEdit" | "Read" => rel(str_of(input, "file_path"), cwd),
        _ => input.to_string().chars().take(500).collect(),
    }
}

/// Lines added and removed according to the tool's structured patch, when it has one.
fn patch_counts(v: &Value) -> Option<(u32, u32)> {
    let hunks = v.pointer("/tool_use_result/structuredPatch")?.as_array()?;
    if hunks.is_empty() {
        return None;
    }
    let (mut added, mut removed) = (0u32, 0u32);
    for line in hunks
        .iter()
        .filter_map(|h| h.get("lines")?.as_array())
        .flatten()
    {
        match line.as_str().and_then(|l| l.chars().next()) {
            Some('+') => added = added.saturating_add(1),
            Some('-') => removed = removed.saturating_add(1),
            _ => {}
        }
    }
    Some((added, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentEnv;
    use crate::model::ActivityKind;

    const WRITE: &str = include_str!("../../tests/fixtures/claude_write_with_permission.jsonl");
    const INTERRUPT: &str = include_str!("../../tests/fixtures/claude_interrupt.jsonl");

    fn cfg(access: Access) -> SessionConfig {
        SessionConfig {
            program: "claude".into(),
            cwd: "/work/project".into(),
            env: AgentEnv::default(),
            model: "haiku".into(),
            effort: None,
            access,
            resume: None,
            append_system_prompt: None,
            raw_sink: None,
        }
    }

    fn feed(p: &mut Claude, lines: &str) -> Vec<AgentEvent> {
        let mut out = Out::default();
        for l in lines.lines() {
            p.line(serde_json::from_str(l).unwrap(), &mut out);
        }
        out.events
    }

    fn nth_line(src: &str, from: usize, to: usize) -> String {
        src.lines()
            .skip(from)
            .take(to - from)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_recorded_write_turn_maps_to_events() {
        let mut p = Claude::new(&cfg(Access::Ask));
        p.send("go".into(), &mut Out::default());
        let events = feed(&mut p, WRITE);
        let kinds: Vec<String> = events
            .iter()
            .map(|e| format!("{e:?}").chars().take(22).collect())
            .collect();
        assert!(
            matches!(&events[0], AgentEvent::SessionStarted { session_id } if session_id == "4fc3f513-5d4c-47e1-9f3b-1bde5687080e"),
            "{kinds:?}"
        );
        let AgentEvent::ToolStarted(call) = &events[1] else {
            panic!("{kinds:?}")
        };
        assert_eq!(
            call.activity,
            Activity {
                kind: ActivityKind::Edit,
                target: "a.txt".into()
            }
        );
        assert_eq!((call.added, call.removed), (Some(1), None));
        let AgentEvent::Permission {
            activity, detail, ..
        } = &events[2]
        else {
            panic!("{kinds:?}")
        };
        assert_eq!(
            (activity.target.as_str(), detail.as_str()),
            ("a.txt", "a.txt")
        );
        assert_eq!(
            events[3],
            AgentEvent::ToolFinished {
                id: call.id.clone(),
                status: ToolStatus::Done,
                added: Some(1),
                removed: None
            }
        );
        // "Done." streamed in two deltas; the final assistant message must not repeat it.
        let text: String = events
            .iter()
            .filter_map(|e| {
                if let AgentEvent::TextDelta(t) = e {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(text, "Done.");
        assert_eq!(
            &events[events.len() - 2..],
            [
                AgentEvent::TextEnd,
                AgentEvent::TurnEnded(TurnEnd::Completed)
            ]
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::Limit { .. } | AgentEvent::LimitCleared))
        );
    }

    #[test]
    fn the_recorded_interrupt_ends_interrupted_and_fails_the_open_tool() {
        let mut p = Claude::new(&cfg(Access::Sandboxed));
        p.send("one".into(), &mut Out::default());
        // The first turn has no stream events: its text must still arrive, once.
        let first = feed(&mut p, &nth_line(INTERRUPT, 0, 14));
        assert!(first.contains(&AgentEvent::TextEnd));
        assert!(
            first
                .iter()
                .any(|e| matches!(e, AgentEvent::TextDelta(t) if t.starts_with("Conclu")))
        );
        assert_eq!(
            first.last(),
            Some(&AgentEvent::TurnEnded(TurnEnd::Completed))
        );
        let failed = first
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::ToolFinished {
                        status: ToolStatus::Failed,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(failed, 2, "both sandbox failures are errors");

        p.send("two".into(), &mut Out::default());
        let mut out = Out::default();
        p.interrupt(&mut out);
        assert_eq!(out.writes[0]["request"]["subtype"], "interrupt");
        let second = feed(&mut p, &nth_line(INTERRUPT, 14, 20));
        let finished: Vec<_> = second
            .iter()
            .filter_map(|e| {
                if let AgentEvent::ToolFinished { id, status, .. } = e {
                    Some((id.as_str(), *status))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            finished,
            [("toolu_017erxw8A9XY3BUzhfuiqC4q", ToolStatus::Failed)]
        );
        assert_eq!(
            second.last(),
            Some(&AgentEvent::TurnEnded(TurnEnd::Interrupted))
        );
        assert!(
            !second
                .iter()
                .any(|e| matches!(e, AgentEvent::SessionStarted { .. })),
            "same id is not repeated"
        );
    }

    fn user_line(uuid: &str) -> Value {
        serde_json::json!({"type": "user", "uuid": uuid, "isReplay": true,
            "message": {"role": "user", "content": [{"type": "text", "text": "x"}]}})
    }

    fn sent_uuid(out: &Out) -> String {
        out.writes.last().unwrap()["uuid"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn result() -> Value {
        serde_json::json!({"type": "result", "subtype": "success", "is_error": false, "queued_turn_count": 0})
    }

    fn ends(events: &[AgentEvent]) -> usize {
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::TurnEnded(_)))
            .count()
    }

    #[test]
    fn a_message_folded_into_the_running_turn_has_no_end_of_its_own() {
        let mut p = Claude::new(&cfg(Access::Ask));
        let mut out = Out::default();
        p.send("one".into(), &mut out);
        let first = sent_uuid(&out);
        p.line(user_line(&first), &mut out);
        p.send("two".into(), &mut out);
        let second = sent_uuid(&out);
        p.line(user_line(&second), &mut out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 1);
        // Idle now: a stray result must not end a turn nobody started.
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 1);
        // And the session takes the next message as a fresh turn.
        p.send("three".into(), &mut out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 2);
    }

    #[test]
    fn a_message_written_while_the_result_was_in_flight_gets_its_own_turn() {
        let mut p = Claude::new(&cfg(Access::Ask));
        let mut out = Out::default();
        p.send("one".into(), &mut out);
        let first = sent_uuid(&out);
        p.line(user_line(&first), &mut out);
        // The result is already produced; we write before reading it.
        p.send("late".into(), &mut out);
        let late = sent_uuid(&out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 1);
        // Claude starts a new turn for it: replay, init, result.
        p.line(user_line(&late), &mut out);
        p.line(
            serde_json::json!({"type": "system", "subtype": "init", "session_id": "s"}),
            &mut out,
        );
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 2);
    }

    #[test]
    fn without_echoes_an_unexpected_turn_still_ends_and_nothing_hangs() {
        let mut p = Claude::new(&cfg(Access::Ask));
        let mut out = Out::default();
        p.send("one".into(), &mut out);
        p.send("late".into(), &mut out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 1);
        // The folded case: nothing follows, so the session is idle.
        p.send("again".into(), &mut out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 2);
        // The race case: a turn starts that nobody counted.
        p.line(
            serde_json::json!({"type": "system", "subtype": "init", "session_id": "s"}),
            &mut out,
        );
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 3);
    }

    #[test]
    fn queued_turns_reported_by_claude_each_get_an_end() {
        let mut p = Claude::new(&cfg(Access::Ask));
        let mut out = Out::default();
        p.send("one".into(), &mut out);
        let mut r = result();
        r["queued_turn_count"] = serde_json::json!(1);
        p.line(r, &mut out);
        p.line(result(), &mut out);
        assert_eq!(ends(&out.events), 2);
    }

    #[test]
    fn subagent_output_is_not_mixed_in() {
        let mut p = Claude::new(&cfg(Access::Ask));
        p.send("go".into(), &mut Out::default());
        let events = feed(
            &mut p,
            r#"{"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"sub"}}}
{"type":"assistant","parent_tool_use_id":"toolu_1","message":{"id":"m","content":[{"type":"text","text":"sub"}]}}"#,
        );
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn an_unknown_event_and_a_limit_are_handled() {
        let mut p = Claude::new(&cfg(Access::Ask));
        p.send("go".into(), &mut Out::default());
        let events = feed(
            &mut p,
            r#"{"type":"brand_new_thing","x":1}
{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1900000000}}
{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1900000000}}
{"type":"result","subtype":"success","is_error":true,"result":"You've hit your limit","terminal_reason":"completed"}
{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning"}}"#,
        );
        assert_eq!(
            events,
            [
                AgentEvent::Limit {
                    resets_at: Some(1_900_000_000_000)
                },
                AgentEvent::TurnEnded(TurnEnd::Failed("You've hit your limit".into())),
                AgentEvent::LimitCleared,
            ]
        );
    }

    #[test]
    fn read_only_denies_other_tools_and_lets_the_web_through() {
        let mut p = Claude::new(&cfg(Access::ReadOnly));
        let req = |id: &str, tool: &str| {
            serde_json::json!({"type": "control_request", "request_id": id, "request": {
                "subtype": "can_use_tool", "tool_name": tool, "input": {"command": "ls"}}})
        };
        let mut out = Out::default();
        for (id, tool) in [
            ("1", "Bash"),
            ("2", "WebSearch"),
            ("3", "AskUserQuestion"),
            ("4", "Read"),
        ] {
            p.line(req(id, tool), &mut out);
        }
        let behavior = |i: usize| out.writes[i]["response"]["response"]["behavior"].clone();
        assert_eq!(
            (behavior(0), behavior(1), behavior(2)),
            ("deny".into(), "allow".into(), "deny".into())
        );
        assert_eq!(
            out.writes[1]["response"]["response"]["updatedInput"],
            serde_json::json!({"command": "ls"})
        );
        assert_eq!(out.writes.len(), 3, "Read is the user's call");
        assert!(matches!(
            out.events.as_slice(),
            [AgentEvent::Permission { .. }]
        ));
    }

    #[test]
    fn args_for_each_access() {
        let host = Host {
            restricts_userns: false,
            var_run_is_link: true,
        };
        let has = |a: &[String], s: &str| a.iter().any(|x| x == s);
        let after = |a: &[String], f: &str| {
            a.iter()
                .position(|x| x == f)
                .and_then(|i| a.get(i + 1))
                .cloned()
        };

        let ro = args(&cfg(Access::ReadOnly), &host);
        assert_eq!(
            after(&ro, "--tools").as_deref(),
            Some("Read,Grep,Glob,WebSearch,WebFetch")
        );
        assert!(has(&ro, "--strict-mcp-config") && has(&ro, "--include-partial-messages"));
        assert_eq!(
            after(&ro, "--settings").as_deref(),
            Some(r#"{"disableAllHooks":true}"#)
        );
        assert_eq!(after(&ro, "--permission-mode").as_deref(), Some("default"));

        let ask = args(&cfg(Access::Ask), &host);
        assert!(after(&ask, "--tools").is_none() && after(&ask, "--settings").is_none());
        let edit = args(&cfg(Access::AutoEdit), &host);
        assert_eq!(
            after(&edit, "--permission-mode").as_deref(),
            Some("acceptEdits")
        );
        for a in [&ro, &ask, &edit] {
            let denied = after(a, "--disallowedTools").unwrap();
            assert!(
                denied.contains("Bash(git push *)")
                    && denied.contains("Bash(gh *)")
                    && denied.contains("ExitPlanMode")
            );
        }

        let sb: Value = serde_json::from_str(
            &after(&args(&cfg(Access::Sandboxed), &host), "--settings").unwrap(),
        )
        .unwrap();
        assert_eq!(sb["sandbox"]["enabled"], true);
        assert_eq!(sb["sandbox"]["autoAllowBashIfSandboxed"], true);
        assert!(
            sb["sandbox"]["network"]["allowAllUnixSockets"].is_null(),
            "no socket opening on an unrestricted kernel"
        );
        // A sandboxed command cannot step outside the sandbox, and cannot reach a git host.
        assert_eq!(sb["sandbox"]["allowUnsandboxedCommands"], false);
        let hosts = sb["sandbox"]["network"]["deniedDomains"].to_string();
        for host in ["github.com", "*.github.com", "gitlab.com", "bitbucket.org"] {
            assert!(hosts.contains(host), "{host} missing from {hosts}");
        }
        for a in [&ro, &ask, &edit] {
            let denied = after(a, "--disallowedTools").unwrap();
            for rule in [
                "Bash(git push *)",
                "Bash(git * push *)",
                // The trailing ` *` also matches the bare command only when it is the
                // rule's only wildcard, so `git -C . push` needs its own rule.
                "Bash(git * push)",
                "Bash(env git *)",
                "Bash(gh *)",
            ] {
                assert!(denied.contains(rule), "{rule} missing from {denied}");
            }
            // `:*` is only the legacy spelling of ` *`: one spelling each, no duplicates.
            assert!(!denied.contains(":*"), "legacy `:*` rule in {denied}");
        }

        let mut c = cfg(Access::Sandboxed);
        c.resume = Some("abc".into());
        c.effort = Some("high".into());
        let strict = Host {
            restricts_userns: true,
            var_run_is_link: false,
        };
        let a = args(&c, &strict);
        assert_eq!(
            (
                after(&a, "--resume").as_deref(),
                after(&a, "--effort").as_deref()
            ),
            (Some("abc"), Some("high"))
        );
        let sb: Value = serde_json::from_str(&after(&a, "--settings").unwrap()).unwrap();
        assert_eq!(sb["sandbox"]["network"]["allowAllUnixSockets"], true);
        let deny = sb["sandbox"]["filesystem"]["denyRead"].as_array().unwrap();
        assert!(
            deny.iter().any(|d| d == "/run/docker.sock")
                && deny.iter().any(|d| d == "/var/run/docker.sock")
        );
        let linked = args(
            &c,
            &Host {
                restricts_userns: true,
                var_run_is_link: true,
            },
        );
        assert!(!after(&linked, "--settings").unwrap().contains("/var/run"));
    }
}
