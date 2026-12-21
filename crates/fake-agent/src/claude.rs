//! Claude Code, `-p --input-format stream-json --output-format stream-json`.

use serde_json::{Value, json};

use crate::{
    Agent, Event, FIXTURE_CLAUDE, Flow, Input, arg_after, emit, fixture, new_id, now_ms, run,
    write_file,
};

struct Claude {
    input: Input,
    session: String,
    model: String,
    mode: String,
    /// `--tools`: the only tools the agent has. None means all.
    tools: Option<Vec<String>>,
    started: bool,
    counter: u32,
    turns: u32,
    last_text: String,
    /// The tool call the agent is waiting on (running or asking), for the interrupt.
    inflight: Option<String>,
    /// The permission request open right now.
    cancel: Option<String>,
    answer: Value,
    /// User messages that arrived during the turn. The real program folds them into it.
    folded: std::collections::VecDeque<String>,
    /// `--replay-user-messages`: echo each message when it is consumed.
    replay: bool,
}

pub async fn serve(input: Input, args: &[String]) {
    let mut agent = Claude {
        input,
        session: arg_after(args, "--resume").unwrap_or_else(new_id),
        model: arg_after(args, "--model").unwrap_or_else(|| "claude-fake-1".into()),
        mode: arg_after(args, "--permission-mode").unwrap_or_else(|| "default".into()),
        tools: arg_after(args, "--tools").map(|t| t.split(',').map(str::to_owned).collect()),
        started: false,
        counter: 0,
        turns: 0,
        last_text: String::new(),
        inflight: None,
        cancel: None,
        answer: Value::Null,
        folded: std::collections::VecDeque::new(),
        replay: args.iter().any(|a| a == "--replay-user-messages"),
    };
    while let Some(message) = agent.input.next().await {
        if message.get("type").and_then(Value::as_str) == Some("user") {
            agent.replay(&message);
            agent.turn(&user_text(&message)).await;
        } else {
            agent.classify(message);
        }
    }
}

fn user_text(message: &Value) -> String {
    match message.pointer("/message/content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text")?.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

impl Claude {
    fn out(&self, mut value: Value) {
        if let Some(object) = value.as_object_mut() {
            object.insert("session_id".into(), json!(self.session));
            object.insert("uuid".into(), json!(new_id()));
        }
        emit(&value);
    }

    fn replay(&self, message: &Value) {
        if self.replay {
            let mut echo = message.clone();
            echo["isReplay"] = json!(true);
            echo["parent_tool_use_id"] = Value::Null;
            self.out(echo);
        }
    }

    fn stream_event(&self, event: Value) {
        self.out(json!({"type": "stream_event", "event": event, "parent_tool_use_id": null}));
    }

    fn respond(request_id: &Value, response: &Value) {
        emit(&json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": response},
        }));
    }

    /// Answers what needs no turn (initialize, other controls) on the spot.
    fn classify(&mut self, message: Value) -> Event {
        let id = message.get("request_id").cloned().unwrap_or(Value::Null);
        match message.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                match message.pointer("/request/subtype").and_then(Value::as_str) {
                    Some("initialize") => {
                        let mut reply =
                            fixture(FIXTURE_CLAUDE, |v| v["type"] == "control_response");
                        reply["response"]["request_id"] = id;
                        emit(&reply);
                        Event::Other
                    }
                    Some("get_usage") => {
                        match crate::usage_mode("CLAUDE_CONFIG_DIR").as_str() {
                            "error" => emit(&json!({"type": "control_response", "response": {
                                "subtype": "error", "request_id": id,
                                "error": "Unsupported control request: get_usage"}})),
                            "none" => Self::respond(&id, &json!({"rate_limits_available": false})),
                            _ => {
                                let mut reply: Value =
                                    serde_json::from_str(crate::FIXTURE_USAGE).unwrap_or_default();
                                reply["response"]["request_id"] = id;
                                emit(&reply);
                            }
                        }
                        Event::Other
                    }
                    Some("interrupt") => {
                        Self::respond(&id, &json!({"still_queued": []}));
                        Event::Interrupt
                    }
                    _ => {
                        Self::respond(&id, &json!({}));
                        Event::Other
                    }
                }
            }
            Some("control_response") => Event::Answer(
                message
                    .pointer("/response/request_id")
                    .cloned()
                    .unwrap_or(Value::Null),
                message
                    .pointer("/response/response")
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            Some("user") => {
                // Real Claude folds a message sent mid-turn into the running turn: the model
                // answers both and there is one result.
                self.replay(&message);
                self.folded.push_back(user_text(&message));
                Event::Other
            }
            _ => Event::Other,
        }
    }

    /// Waits for the answer to `request_id`. None when interrupted first.
    /// Without a request id only an interrupt ends the wait.
    async fn wait(&mut self, request_id: Option<&str>) -> Option<Value> {
        loop {
            let message = self.input.recv().await;
            match self.classify(message) {
                Event::Interrupt => return None,
                Event::Answer(id, body) if request_id.is_some() && id.as_str() == request_id => {
                    return Some(body);
                }
                _ => {}
            }
        }
    }

    async fn turn(&mut self, prompt: &str) {
        if !self.started {
            self.started = true;
            let tools = self
                .tools
                .clone()
                .unwrap_or_else(|| ["Bash", "Edit", "Read", "Write"].map(String::from).to_vec());
            self.out(json!({
                "type": "system", "subtype": "init", "cwd": std::env::current_dir().ok(), "tools": tools,
                "model": self.model, "permissionMode": self.mode, "claude_code_version": "0.0.0-fake",
            }));
        }
        self.turns += 1;
        self.last_text.clear();
        self.out(json!({"type": "system", "subtype": "status", "status": "requesting"}));
        let mut flow = run(self, prompt).await;
        while flow == Flow::Continue
            && let Some(next) = self.folded.pop_front()
        {
            flow = run(self, &next).await;
        }
        if flow == Flow::Continue {
            let text = self.last_text.clone();
            self.result("success", false, &text, "completed");
        }
    }

    fn result(&self, subtype: &str, is_error: bool, text: &str, terminal_reason: &str) {
        if !is_error {
            self.out(json!({"type": "rate_limit_event", "rate_limit_info": {
                "status": "allowed", "resetsAt": now_ms() / 1000 + 18000, "rateLimitType": "five_hour",
            }}));
        }
        self.out(json!({
            "type": "result", "subtype": subtype, "is_error": is_error, "result": text, "stop_reason": "end_turn",
            "num_turns": self.turns, "duration_ms": 1, "total_cost_usd": 0, "terminal_reason": terminal_reason,
            "queued_turn_count": self.input.queued_len(), "usage": {"input_tokens": 1, "output_tokens": 1},
        }));
    }

    fn begin(&mut self) -> String {
        self.counter += 1;
        let id = format!("msg_fake{:04}", self.counter);
        self.stream_event(json!({"type": "message_start", "message": {
            "model": self.model, "id": id, "type": "message", "role": "assistant", "content": [],
            "stop_reason": null, "usage": {"input_tokens": 1, "output_tokens": 1},
        }}));
        id
    }

    fn end(&self, stop_reason: &str) {
        self.stream_event(json!({"type": "message_delta", "delta": {"stop_reason": stop_reason}, "usage": {"output_tokens": 1}}));
        self.stream_event(json!({"type": "message_stop"}));
    }

    fn assistant(&self, id: &str, block: Value) {
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "message": {
            "model": self.model, "id": id, "type": "message", "role": "assistant", "content": [block],
            "stop_reason": null, "usage": {"input_tokens": 1, "output_tokens": 1},
        }}));
    }

    fn text_delta(&self, text: &str) {
        self.stream_event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}));
    }

    fn block_start(&self, block: &Value) {
        self.stream_event(
            json!({"type": "content_block_start", "index": 0, "content_block": block}),
        );
    }

    fn block_stop(&self) {
        self.stream_event(json!({"type": "content_block_stop", "index": 0}));
    }

    /// Announces a tool call the way the real stream does. Returns its id.
    fn start_tool(&mut self, name: &str, input: &Value) -> (String, String) {
        let message = self.begin();
        let tool_id = format!("toolu_fake{:04}", self.counter);
        self.block_start(&json!({"type": "tool_use", "id": tool_id, "name": name, "input": {}}));
        self.stream_event(json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "input_json_delta", "partial_json": input.to_string()}}));
        self.assistant(
            &message,
            json!({"type": "tool_use", "id": tool_id, "name": name, "input": input}),
        );
        self.block_stop();
        self.inflight = Some(tool_id.clone());
        (message, tool_id)
    }

    /// A tool call, with a permission request first when `ask`. `Some(true)` when it ran.
    /// None when the turn was interrupted.
    async fn tool(
        &mut self,
        name: &str,
        input: Value,
        ask: bool,
        act: impl FnOnce() -> Result<String, String>,
    ) -> Option<bool> {
        let (_, tool_id) = self.start_tool(name, &input);
        let available = self
            .tools
            .as_ref()
            .is_none_or(|t| t.iter().any(|x| x == name || x == "default"));
        let mut allowed = available;
        if available && ask {
            let request_id = new_id();
            emit(
                &json!({"type": "control_request", "request_id": request_id, "request": {
                    "subtype": "can_use_tool", "tool_name": name, "display_name": name, "input": input,
                    "description": name, "permission_suggestions": [
                        {"type": "setMode", "mode": "acceptEdits", "destination": "session"},
                        {"type": "addRules", "rules": [{"toolName": name}], "behavior": "allow", "destination": "localSettings"},
                    ], "tool_use_id": tool_id,
                }}),
            );
            self.cancel = Some(request_id.clone());
            let Some(answer) = self.wait(Some(&request_id)).await else {
                self.interrupted().await;
                return None;
            };
            self.cancel = None;
            allowed = answer.get("behavior").and_then(Value::as_str) == Some("allow");
            self.answer = answer;
        }
        self.end("tool_use");
        let outcome = match (available, allowed) {
            (false, _) => Err(format!("No such tool available: {name}")),
            (true, false) => Err(
                "The user doesn't want to proceed with this tool use. The tool use was rejected."
                    .into(),
            ),
            (true, true) => act(),
        };
        let (content, is_error) = match &outcome {
            Ok(text) => (text, false),
            Err(text) => (text, true),
        };
        self.inflight = None;
        self.out(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
            {"tool_use_id": tool_id, "type": "tool_result", "content": content, "is_error": is_error},
        ]}}));
        Some(outcome.is_ok())
    }
}

impl Agent for Claude {
    async fn say(&mut self, text: &str) {
        let id = self.begin();
        self.block_start(&json!({"type": "text", "text": ""}));
        self.text_delta(text);
        self.assistant(&id, json!({"type": "text", "text": text}));
        self.block_stop();
        self.end("end_turn");
        self.last_text = text.to_owned();
    }

    async fn stream(&mut self, deltas: usize) -> Flow {
        let id = self.begin();
        self.block_start(&json!({"type": "text", "text": ""}));
        let mut text = String::new();
        for i in 0..deltas {
            let piece = format!("w{i} ");
            self.text_delta(&piece);
            text.push_str(&piece);
            // Lets an interrupt sent meanwhile reach us.
            tokio::task::yield_now().await;
            if self.interrupt_pending() {
                self.interrupted().await;
                return Flow::Stop;
            }
        }
        self.assistant(&id, json!({"type": "text", "text": text}));
        self.block_stop();
        self.end("end_turn");
        self.last_text = text;
        Flow::Continue
    }

    async fn write(&mut self, path: &str, content: &str) -> Flow {
        let ask = !matches!(
            self.mode.as_str(),
            "acceptEdits" | "bypassPermissions" | "dontAsk" | "auto"
        );
        let act = || {
            write_file(path, content)
                .map(|()| format!("File created successfully at: {path}"))
                .map_err(|e| e.to_string())
        };
        match self
            .tool(
                "Write",
                json!({"file_path": path, "content": content}),
                ask,
                act,
            )
            .await
        {
            Some(_) => Flow::Continue,
            None => Flow::Stop,
        }
    }

    async fn ask(&mut self, command: &str) -> Flow {
        let ask = self.mode != "bypassPermissions";
        let input = json!({"command": command, "description": command});
        match self
            .tool("Bash", input, ask, || Ok(format!("ran: {command}")))
            .await
        {
            Some(true) => self.say(&format!("ran: {command}")).await,
            Some(false) => self.say(&format!("denied: {command}")).await,
            None => return Flow::Stop,
        }
        Flow::Continue
    }

    async fn ask_all(&mut self, commands: &[String]) -> Flow {
        let ids: Vec<String> = commands
            .iter()
            .map(|command| {
                let request_id = new_id();
                emit(&json!({"type": "control_request", "request_id": request_id, "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "display_name": "Bash",
                    "input": {"command": command, "description": command}, "description": "Bash",
                    "permission_suggestions": [], "tool_use_id": format!("toolu_{request_id}"),
                }}));
                request_id
            })
            .collect();
        // The answers come in any order; each one settles the request it names.
        let mut allowed: Vec<Option<bool>> = vec![None; ids.len()];
        while allowed.iter().any(Option::is_none) {
            let message = self.input.recv().await;
            match self.classify(message) {
                Event::Interrupt => {
                    self.interrupted().await;
                    return Flow::Stop;
                }
                Event::Answer(id, body) => {
                    let pos = ids.iter().position(|i| id.as_str() == Some(i));
                    if let Some(slot) = pos.and_then(|p| allowed.get_mut(p)) {
                        *slot = Some(body.get("behavior").and_then(Value::as_str) == Some("allow"));
                    }
                }
                Event::Other => {}
            }
        }
        for (command, allowed) in commands.iter().zip(allowed) {
            let word = if allowed == Some(true) {
                "ran"
            } else {
                "denied"
            };
            self.say(&format!("{word}: {command}")).await;
        }
        Flow::Continue
    }

    async fn hang(&mut self) -> Flow {
        // Like the recording: a command that never ends, interrupted from outside.
        self.start_tool(
            "Bash",
            &json!({"command": "sleep 60", "description": "Sleep"}),
        );
        self.wait(None).await;
        self.interrupted().await;
        Flow::Stop
    }

    async fn wait_fold(&mut self) -> Flow {
        while self.folded.is_empty() {
            let message = self.input.recv().await;
            if let Event::Interrupt = self.classify(message) {
                self.interrupted().await;
                return Flow::Stop;
            }
        }
        Flow::Continue
    }

    async fn ask_user(&mut self) -> Flow {
        let input = json!({"questions": [{"question": "Which one?", "options": []}]});
        match self
            .tool("AskUserQuestion", input, true, || Ok("answered".into()))
            .await
        {
            Some(true) => self.say("askuser: allowed").await,
            Some(false) => self.say("askuser: denied").await,
            None => return Flow::Stop,
        }
        Flow::Continue
    }

    fn last_answer(&self) -> Value {
        self.answer.clone()
    }

    async fn limit(&mut self, resets_at: i64) -> Flow {
        let text = format!("You've hit your limit · resets {resets_at}");
        self.out(json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": "rejected", "resetsAt": resets_at, "rateLimitType": "five_hour", "isUsingOverage": false,
        }}));
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "error": "rate_limit", "message": {
            "model": "<synthetic>", "id": "msg_fakelimit", "type": "message", "role": "assistant",
            "content": [{"type": "text", "text": text}], "stop_reason": "stop_sequence",
        }}));
        self.result("success", true, &text, "completed");
        Flow::Stop
    }

    fn unknown_event(&mut self) {
        self.out(json!({"type": "fake_unknown_event", "payload": {"n": 1}}));
        self.out(json!({"type": "system", "subtype": "fake_unknown_subtype"}));
        self.stream_event(json!({"type": "fake_unknown_stream_event"}));
    }

    fn interrupt_pending(&mut self) -> bool {
        while let Some(message) = self.input.try_next() {
            if let Event::Interrupt = self.classify(message) {
                return true;
            }
        }
        false
    }

    async fn interrupted(&mut self) {
        self.folded.clear();
        // As recorded in claude_interrupt.jsonl: the running tool fails, the user text names
        // it, then a result with an aborted terminal reason.
        if let Some(request) = self.cancel.take() {
            emit(&json!({"type": "control_cancel_request", "request_id": request}));
        }
        let reason = if let Some(tool) = self.inflight.take() {
            self.out(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
                {"type": "tool_result", "is_error": true, "tool_use_id": tool,
                 "content": "The user doesn't want to proceed with this tool use. The tool use was rejected."},
            ]}, "tool_use_result": "User rejected tool use"}));
            self.out(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
                {"type": "text", "text": "[Request interrupted by user for tool use]"},
            ]}}));
            "aborted_tools"
        } else {
            self.out(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
                {"type": "text", "text": "[Request interrupted by user]"},
            ]}}));
            "aborted_streaming"
        };
        self.result("error_during_execution", true, "", reason);
    }
}
