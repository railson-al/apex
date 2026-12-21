//! Codex, `app-server`: JSON-RPC over stdio without the `jsonrpc` field.

use serde_json::{Value, json};

use crate::{
    Agent, Event, FIXTURE_CODEX, Flow, Input, emit, fixture, new_id, now_ms, run, write_file,
};

struct Codex {
    input: Input,
    thread: String,
    cwd: String,
    approval: String,
    /// `read-only`, `workspace-write` or `danger-full-access`.
    sandbox: String,
    turn: String,
    items: u32,
    /// Ids of the requests we send to the client (approvals).
    requests: u64,
    limited: Option<i64>,
    answer: Value,
    instructions: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    resumed: bool,
    api_key_login: bool,
}

pub async fn serve(input: Input) {
    let mut agent = Codex {
        input,
        thread: new_id(),
        cwd: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default(),
        approval: "on-request".into(),
        sandbox: "workspace-write".into(),
        turn: String::new(),
        items: 0,
        requests: 0,
        limited: None,
        answer: Value::Null,
        instructions: None,
        model: None,
        effort: None,
        resumed: false,
        api_key_login: false,
    };
    while let Some(message) = agent.input.next().await {
        if method(&message) == Some("turn/start") {
            agent.turn(&message).await;
        } else {
            agent.classify(message);
        }
    }
}

fn method(message: &Value) -> Option<&str> {
    message.get("method").and_then(Value::as_str)
}

fn notify(method: &str, params: Value) {
    emit(&json!({"method": method, "params": params, "emittedAtMs": now_ms()}));
}

fn reply(id: &Value, result: Value) {
    emit(&json!({"id": id, "result": result}));
}

/// The recorded result of request number `id`.
fn recorded(id: u64) -> Value {
    fixture(FIXTURE_CODEX, |v| {
        v["id"] == id && v.get("result").is_some()
    })["result"]
        .clone()
}

fn sandbox_kind(sandbox: &str) -> &'static str {
    match sandbox {
        "read-only" => "readOnly",
        "workspace-write" => "workspaceWrite",
        _ => "dangerFullAccess",
    }
}

fn sandbox_name(kind: &str) -> &'static str {
    match kind {
        "readOnly" => "read-only",
        "workspaceWrite" => "workspace-write",
        _ => "danger-full-access",
    }
}

impl Codex {
    /// Answers what needs no turn on the spot.
    fn classify(&mut self, message: Value) -> Event {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        match method(&message) {
            Some("turn/interrupt") => {
                reply(&id, json!({}));
                Event::Interrupt
            }
            Some("turn/start") => {
                self.input.queue(message);
                Event::Other
            }
            Some("turn/steer") => {
                let params = message.get("params").unwrap_or(&Value::Null);
                if params.get("expectedTurnId").and_then(Value::as_str) == Some(self.turn.as_str())
                {
                    reply(&id, json!({"turnId": self.turn}));
                    let text = params
                        .pointer("/input/0/text")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    self.say_now(&format!("steered: {text}"));
                } else {
                    emit(
                        &json!({"id": id, "error": {"code": -32600, "message": "no active turn to steer"}}),
                    );
                }
                Event::Other
            }
            Some(name) => {
                self.simple(name, &id, message.get("params").unwrap_or(&Value::Null));
                Event::Other
            }
            None => Event::Answer(
                id,
                message
                    .get("result")
                    .cloned()
                    .unwrap_or_else(|| json!({"__error": message.get("error")})),
            ),
        }
    }

    fn simple(&mut self, name: &str, id: &Value, params: &Value) {
        match name {
            "initialized" => {}
            "initialize" => reply(id, recorded(1)),
            "model/list" => {
                // Two pages, the second with a hidden model, to exercise pagination.
                let mut all = recorded(2);
                let models = all["data"].as_array().cloned().unwrap_or_default();
                let split = 3.min(models.len());
                let second = params.get("cursor").and_then(Value::as_str) == Some("page2");
                let mut page: Vec<Value> = if second {
                    models[split..].to_vec()
                } else {
                    models[..split].to_vec()
                };
                if second {
                    let mut hidden = page.first().cloned().unwrap_or(Value::Null);
                    hidden["id"] = json!("hidden-model");
                    hidden["model"] = json!("hidden-model");
                    hidden["hidden"] = json!(true);
                    page.push(hidden);
                }
                all["data"] = json!(page);
                all["nextCursor"] = if second { Value::Null } else { json!("page2") };
                reply(id, all);
            }
            "account/rateLimits/read" => match crate::usage_mode("CODEX_HOME").as_str() {
                "error" => emit(&json!({"id": id, "error": {
                    "code": -32600, "message": "codex account authentication required to read rate limits"}})),
                "old" => emit(&json!({"id": id, "error": {
                    "code": -32601, "message": "Method not found"}})),
                "none" => reply(
                    id,
                    json!({"rateLimits": {"primary": null, "secondary": null}}),
                ),
                _ => reply(id, self.rate_limits()),
            },
            "account/login/start" => {
                self.api_key_login = params.get("type").and_then(Value::as_str) == Some("apiKey");
                reply(id, json!({"type": "apiKey"}));
            }
            "account/read" => {
                let account = if self.api_key_login {
                    json!({"type": "apiKey"})
                } else if std::env::var_os("CODEX_HOME").is_some_and(|d| {
                    std::path::Path::new(&d)
                        .join(crate::LOGGED_OUT_FILE)
                        .exists()
                }) {
                    Value::Null
                } else {
                    json!({"type": "chatgpt", "email": crate::FAKE_EMAIL, "planType": "plus", "workspaceName": null})
                };
                reply(
                    id,
                    json!({"account": account, "userId": null, "requiresOpenaiAuth": true}),
                );
            }
            "thread/start" | "thread/resume" => {
                if let Some(resumed) = params.get("threadId").and_then(Value::as_str) {
                    self.thread = resumed.to_owned();
                }
                let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
                self.approval = text("approvalPolicy").unwrap_or_else(|| self.approval.clone());
                self.sandbox = text("sandbox").unwrap_or_else(|| self.sandbox.clone());
                self.cwd = text("cwd").unwrap_or_else(|| self.cwd.clone());
                self.instructions = text("developerInstructions").or(self.instructions.take());
                self.model = text("model").or(self.model.take());
                self.resumed = name == "thread/resume";
                let mut result = recorded(4);
                result["thread"]["id"] = json!(self.thread);
                result["thread"]["sessionId"] = json!(self.thread);
                result["thread"]["cwd"] = json!(self.cwd);
                result["cwd"] = json!(self.cwd);
                result["approvalPolicy"] = json!(self.approval);
                result["sandbox"]["type"] = json!(sandbox_kind(&self.sandbox));
                reply(id, result.clone());
                if name == "thread/start" {
                    notify("thread/started", json!({"thread": result["thread"]}));
                }
            }
            _ if !id.is_null() => emit(
                &json!({"id": id, "error": {"code": -32601, "message": format!("unknown method {name}")}}),
            ),
            _ => {}
        }
    }

    /// The recorded rate limits, with the limit marked as reached once `[[limit]]` ran.
    fn rate_limits(&self) -> Value {
        let mut result = recorded(3);
        if let Some(resets_at) = self.limited {
            for path in ["/rateLimits", "/rateLimitsByLimitId/codex"] {
                if let Some(snapshot) = result.pointer_mut(path) {
                    snapshot["primary"]["usedPercent"] = json!(100);
                    snapshot["primary"]["resetsAt"] = json!(resets_at);
                    snapshot["rateLimitReachedType"] = json!("rate_limit_reached");
                }
            }
            result["ordinaryUsageAllowed"] = json!(false);
        }
        result
    }

    /// Waits for the answer to the request `request_id`. None when interrupted first.
    /// Without a request id only an interrupt ends the wait.
    async fn wait(&mut self, request_id: Option<u64>) -> Option<Value> {
        loop {
            let message = self.input.recv().await;
            match self.classify(message) {
                Event::Interrupt => return None,
                Event::Answer(id, body) if request_id.is_some() && id.as_u64() == request_id => {
                    return Some(body);
                }
                _ => {}
            }
        }
    }

    fn turn_json(&self, status: &str, error: &Value) -> Value {
        json!({
            "id": self.turn, "clientTurnId": null, "rootTurnId": self.turn, "items": [],
            "itemsView": "notLoaded", "status": status, "error": error,
            "startedAt": null, "completedAt": null, "durationMs": null,
        })
    }

    async fn turn(&mut self, message: &Value) {
        let params = message.get("params").unwrap_or(&Value::Null);
        if let Some(policy) = params.get("approvalPolicy").and_then(Value::as_str) {
            self.approval = policy.to_owned();
        }
        if let Some(kind) = params
            .pointer("/sandboxPolicy/type")
            .and_then(Value::as_str)
        {
            self.sandbox = sandbox_name(kind).to_owned();
        }
        self.effort = params
            .get("effort")
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.limited = None;
        let input = params
            .get("input")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let prompt = input
            .iter()
            .filter_map(|i| i.get("text")?.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        self.turn = new_id();
        reply(
            message.get("id").unwrap_or(&Value::Null),
            json!({"turn": self.turn_json("inProgress", &Value::Null)}),
        );
        self.status(json!({"type": "active", "activeFlags": []}));
        notify(
            "turn/started",
            json!({"threadId": self.thread, "turn": self.turn_json("inProgress", &Value::Null)}),
        );
        let user = json!({"type": "userMessage", "id": self.item_id(), "clientId": null,
            "content": [{"type": "text", "text": prompt, "text_elements": []}]});
        self.item("item/started", &user);
        self.item("item/completed", &user);

        if run(self, &prompt).await == Flow::Continue {
            notify(
                "account/rateLimits/updated",
                json!({"rateLimits": self.rate_limits()["rateLimits"]}),
            );
            self.end("completed", &Value::Null);
        }
    }

    fn end(&self, status: &str, error: &Value) {
        self.status(json!({"type": "idle"}));
        notify(
            "turn/completed",
            json!({"threadId": self.thread, "turn": self.turn_json(status, error)}),
        );
    }

    fn status(&self, status: Value) {
        notify(
            "thread/status/changed",
            json!({"threadId": self.thread, "status": status}),
        );
    }

    fn item_id(&mut self) -> String {
        self.items += 1;
        format!("item-{}", self.items)
    }

    fn item(&self, method: &str, item: &Value) {
        let mut params = json!({"item": item, "threadId": self.thread, "turnId": self.turn, "startedAtMs": now_ms()});
        if method == "item/completed" {
            params["completedAtMs"] = json!(now_ms());
        }
        notify(method, params);
    }

    /// An agent message from outside a directive (a steer arrives in the middle of a turn).
    fn say_now(&mut self, text: &str) {
        let id = self.item_id();
        self.item("item/started", &Self::message(&id, ""));
        self.delta(&id, text);
        self.item("item/completed", &Self::message(&id, text));
    }

    fn message(id: &str, text: &str) -> Value {
        json!({"type": "agentMessage", "moderation": null, "id": id, "text": text, "phase": "final_answer",
            "memoryCitation": null, "delivery": null, "questions": null})
    }

    fn delta(&self, item_id: &str, text: &str) {
        notify(
            "item/agentMessage/delta",
            json!({"threadId": self.thread, "turnId": self.turn, "itemId": item_id, "delta": text}),
        );
    }

    fn command(&self, id: &str, command: &str, status: &str, exit_code: Option<i32>) -> Value {
        json!({"type": "commandExecution", "id": id, "pluginId": null, "scriptPath": null,
            "command": format!("/usr/bin/bash -lc '{command}'"), "cwd": self.cwd, "processId": null,
            "source": "agent", "status": status, "commandActions": [{"type": "unknown", "command": command}],
            "aggregatedOutput": exit_code.map(|_| format!("ran: {command}\n")), "exitCode": exit_code, "durationMs": null})
    }

    /// Asks the client to approve the item. Some(true) when accepted, None when interrupted.
    async fn approve(&mut self, method: &str, item_id: &str, extra: Value) -> Option<bool> {
        let request = self.requests;
        self.requests += 1;
        self.status(json!({"type": "active", "activeFlags": ["waitingOnApproval"]}));
        let mut params = json!({"threadId": self.thread, "turnId": self.turn, "itemId": item_id,
            "startedAtMs": now_ms(), "environmentId": "local"});
        if let (Some(base), Some(more)) = (params.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        emit(&json!({"method": method, "id": request, "params": params}));
        let Some(answer) = self.wait(Some(request)).await else {
            self.interrupted().await;
            return None;
        };
        notify(
            "serverRequest/resolved",
            json!({"threadId": self.thread, "requestId": request}),
        );
        self.status(json!({"type": "active", "activeFlags": []}));
        self.answer = answer.clone();
        let decision = answer.get("decision");
        let accepted = decision
            .and_then(Value::as_str)
            .is_some_and(|d| d.starts_with("accept"))
            || decision
                .and_then(Value::as_object)
                .is_some_and(|o| o.keys().any(|k| k.starts_with("accept")));
        Some(accepted)
    }
}

impl Agent for Codex {
    async fn say(&mut self, text: &str) {
        let id = self.item_id();
        self.item("item/started", &Self::message(&id, ""));
        self.delta(&id, text);
        self.item("item/completed", &Self::message(&id, text));
    }

    async fn stream(&mut self, deltas: usize) -> Flow {
        let id = self.item_id();
        self.item("item/started", &Self::message(&id, ""));
        let mut text = String::new();
        for i in 0..deltas {
            let piece = format!("w{i} ");
            self.delta(&id, &piece);
            text.push_str(&piece);
            // Lets an interrupt sent meanwhile reach us.
            tokio::task::yield_now().await;
            if self.interrupt_pending() {
                self.interrupted().await;
                return Flow::Stop;
            }
        }
        self.item("item/completed", &Self::message(&id, &text));
        Flow::Continue
    }

    async fn write(&mut self, path: &str, content: &str) -> Flow {
        let id = self.item_id();
        let file_change = |status: &str| {
            json!({"type": "fileChange", "id": id, "status": status,
                "changes": [{"path": path, "kind": {"type": "add"}, "diff": content}]})
        };
        self.item("item/started", &file_change("inProgress"));
        let allowed = if self.sandbox != "read-only" {
            true
        } else if self.approval == "never" {
            false
        } else {
            let extra = json!({"reason": null, "grantRoot": null});
            match self
                .approve("item/fileChange/requestApproval", &id, extra)
                .await
            {
                Some(accepted) => accepted,
                None => return Flow::Stop,
            }
        };
        let status = match allowed {
            true if write_file(path, content).is_ok() => "completed",
            true => "failed",
            false => "declined",
        };
        self.item("item/completed", &file_change(status));
        Flow::Continue
    }

    async fn ask(&mut self, command: &str) -> Flow {
        let id = self.item_id();
        self.item(
            "item/started",
            &self.command(&id, command, "inProgress", None),
        );
        let allowed = if self.approval == "never" {
            false
        } else {
            let extra = json!({"kind": "command", "command": format!("/usr/bin/bash -lc '{command}'"),
                "cwd": self.cwd, "commandActions": [{"type": "unknown", "command": command}],
                "availableDecisions": ["accept", "cancel"]});
            match self
                .approve("item/commandExecution/requestApproval", &id, extra)
                .await
            {
                Some(accepted) => accepted,
                None => return Flow::Stop,
            }
        };
        let done = if allowed {
            self.command(&id, command, "completed", Some(0))
        } else {
            self.command(&id, command, "declined", None)
        };
        self.item("item/completed", &done);
        self.say(&format!(
            "{}: {command}",
            if allowed { "ran" } else { "denied" }
        ))
        .await;
        Flow::Continue
    }

    async fn ask_user(&mut self) -> Flow {
        let id = self.item_id();
        let request = self.requests;
        self.requests += 1;
        emit(
            &json!({"method": "item/tool/requestUserInput", "id": request, "params": {
            "threadId": self.thread, "turnId": self.turn, "itemId": id, "questions": [],
            "isBlocking": true, "autoResolutionMs": null}}),
        );
        let Some(answer) = self.wait(Some(request)).await else {
            self.interrupted().await;
            return Flow::Stop;
        };
        let denied = answer.get("__error").is_some();
        self.answer = answer;
        self.say(if denied {
            "askuser: denied"
        } else {
            "askuser: allowed"
        })
        .await;
        Flow::Continue
    }

    fn last_answer(&self) -> Value {
        self.answer.clone()
    }

    fn extras(&self) -> Value {
        json!({"approvalPolicy": self.approval, "sandbox": self.sandbox, "instructions": self.instructions,
            "model": self.model, "effort": self.effort, "resumed": self.resumed,
            "apiKeyLogin": self.api_key_login, "thread": self.thread})
    }

    async fn hang(&mut self) -> Flow {
        // As recorded in codex_interrupt.jsonl: a command still running when the turn is interrupted.
        let id = self.item_id();
        self.item(
            "item/started",
            &self.command(&id, "sleep 60", "inProgress", None),
        );
        self.wait(None).await;
        self.interrupted().await;
        Flow::Stop
    }

    async fn limit(&mut self, resets_at: i64) -> Flow {
        self.limited = Some(resets_at);
        let error = json!({"message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded",
            "additionalDetails": null, "misalignment": null});
        notify(
            "error",
            json!({"error": error, "willRetry": false, "threadId": self.thread, "turnId": self.turn}),
        );
        notify(
            "account/rateLimits/updated",
            json!({"rateLimits": self.rate_limits()["rateLimits"]}),
        );
        self.end("failed", &error);
        Flow::Stop
    }

    fn unknown_event(&mut self) {
        notify("fake/unknownEvent", json!({"n": 1}));
        let item = json!({"type": "fakeItem", "id": self.item_id()});
        self.item("item/started", &item);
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
        self.end("interrupted", &Value::Null);
    }
}
