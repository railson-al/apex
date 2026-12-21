//! Asks a provider who is logged in and which models the account has.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::{ChildStdin, ChildStdout};

use super::io::{Child, Line, LineReader, MAX_LINE, launch, text};
use super::{AgentEnv, codex, model_info};
use crate::error::{Error, Result};
use crate::model::{ModelInfo, Provider};

pub(super) const TIMEOUT: Duration = Duration::from_secs(20);
const CLAUDE_REQUEST: &str = "apex-probe";

/// What the program said about the account. `email` is private: `Debug` hides it.
#[derive(Clone, PartialEq)]
pub struct Probe {
    pub logged_in: bool,
    pub models: Vec<ModelInfo>,
    /// Who is logged in. None for an API key, or when the program does not say.
    pub email: Option<String>,
    /// The provider's own word for the plan, as received ("pro", "plus").
    pub plan: Option<String>,
}

impl std::fmt::Debug for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Probe")
            .field("logged_in", &self.logged_in)
            .field("models", &self.models.len())
            .field("email", &self.email.as_ref().map(|_| "***"))
            .field("plan", &self.plan)
            .finish()
    }
}

const MAX_EMAIL: usize = 254;
const MAX_PLAN: usize = 40;

/// Provider output is untrusted: only a string, no control characters, trimmed, bounded.
/// Blank is nothing.
pub(super) fn clean(value: Option<&Value>, max: usize) -> Option<String> {
    let text: String = value?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(max).collect())
}

/// The shape of `claude auth status`: `loggedIn`, `email`, `subscriptionType`, `planTier`.
pub(crate) struct ClaudeStatus {
    pub logged_in: bool,
    pub email: Option<String>,
    pub plan: Option<String>,
}

pub(crate) fn claude_status(out: &str) -> Option<ClaudeStatus> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    let logged_in = v.get("loggedIn").and_then(Value::as_bool)?;
    let plan =
        clean(v.get("subscriptionType"), MAX_PLAN).or_else(|| clean(v.get("planTier"), MAX_PLAN));
    Some(ClaudeStatus {
        logged_in,
        email: clean(v.get("email"), MAX_EMAIL),
        plan,
    })
}

/// The `account` of Codex's `account/read`: `{type: "chatgpt", email, planType}`, or null.
pub(crate) fn codex_identity(result: &Value) -> (Option<String>, Option<String>) {
    match result.get("account") {
        Some(a) if a.is_object() => (
            clean(a.get("email"), MAX_EMAIL),
            clean(a.get("planType"), MAX_PLAN),
        ),
        _ => (None, None),
    }
}

/// Starts the program just long enough to ask, then kills it. 20 seconds at most.
pub async fn probe(provider: Provider, program: &Path, env: &AgentEnv) -> Result<Probe> {
    let run = async {
        match provider {
            Provider::Claude => claude(program, env).await,
            Provider::Codex => codex(program, env).await,
        }
    };
    within_timeout(run, env).await
}

/// Runs a conversation with a program for `TIMEOUT` at most. A message the program wrote
/// never carries the account's key.
pub(super) async fn within_timeout<T>(
    run: impl std::future::Future<Output = Result<T>>,
    env: &AgentEnv,
) -> Result<T> {
    tokio::time::timeout(TIMEOUT, run)
        .await
        .map_err(|_| Error::Agent("probe timed out".into()))?
        .map_err(|e| match e {
            Error::Agent(m) => Error::Agent(env.redact(&m).into_owned()),
            other => other,
        })
}

/// Request/response over the child's pipes. Dropping it kills the process tree.
pub(super) struct Conn {
    stdin: ChildStdin,
    lines: LineReader<ChildStdout>,
    _tree: crate::platform::ProcessTree,
}

impl Conn {
    pub(super) async fn open(
        provider: Provider,
        program: &Path,
        args: &[String],
        env: &AgentEnv,
    ) -> Result<Self> {
        let Child {
            tree,
            stdin,
            stdout,
            stderr,
        } = launch(provider, program, args, &std::env::temp_dir(), env).await?;
        drop(stderr);
        Ok(Self {
            stdin,
            lines: LineReader::new(stdout),
            _tree: tree,
        })
    }

    pub(super) async fn write(&mut self, v: &Value) -> Result<()> {
        self.stdin.write_all(format!("{v}\n").as_bytes()).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    /// Reads until a line satisfies `want`; the provider's other chatter is skipped.
    pub(super) async fn read_until(&mut self, want: impl Fn(&Value) -> bool) -> Result<Value> {
        loop {
            match self.lines.next(MAX_LINE).await? {
                Some(Line::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&t)
                        && want(&v)
                    {
                        return Ok(v);
                    }
                }
                Some(Line::Skipped(_)) => {}
                None => return Err(Error::Agent("program ended before answering".into())),
            }
        }
    }

    /// The whole reply of a JSON-RPC call, an error reply included.
    pub(super) async fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value> {
        self.write(&json!({"id": id, "method": method, "params": params}))
            .await?;
        self.read_until(|v| {
            v.get("method").is_none() && v.get("id").and_then(Value::as_i64) == Some(id)
        })
        .await
    }

    pub(super) async fn rpc(&mut self, id: i64, method: &str, params: Value) -> Result<Value> {
        let reply = self.request(id, method, params).await?;
        match reply.get("error") {
            Some(e) => Err(Error::Agent(format!(
                "{method}: {}",
                text(e, "message").unwrap_or("failed")
            ))),
            None => Ok(reply.get("result").cloned().unwrap_or(Value::Null)),
        }
    }

    /// Starts a Codex app server and does the handshake. The next request id is 2.
    pub(super) async fn codex_open(program: &Path, env: &AgentEnv) -> Result<Self> {
        let args = codex::server_args(env.api_key.is_some());
        let mut conn = Self::open(Provider::Codex, program, &args, env).await?;
        let info = json!({"name": "apex", "title": "Apex", "version": env!("CARGO_PKG_VERSION")});
        conn.rpc(
            1,
            "initialize",
            json!({"clientInfo": info, "capabilities": null}),
        )
        .await?;
        conn.write(&json!({"method": "initialized"})).await?;
        Ok(conn)
    }

    /// Starts Claude's stream-json conversation and asks it to `initialize`. Returns the
    /// connection and the program's answer.
    pub(super) async fn claude_open(program: &Path, env: &AgentEnv) -> Result<(Self, Value)> {
        let args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--strict-mcp-config",
            "--settings",
            r#"{"disableAllHooks":true}"#,
        ]
        .map(String::from)
        .into();
        let mut conn = Self::open(Provider::Claude, program, &args, env).await?;
        let reply = conn
            .control(CLAUDE_REQUEST, json!({"subtype": "initialize"}))
            .await?;
        if text(reply.get("response").unwrap_or(&Value::Null), "subtype") != Some("success") {
            return Err(Error::Agent("claude refused initialize".into()));
        }
        Ok((conn, reply))
    }

    /// One Claude `control_request` and its `control_response`, whole.
    pub(super) async fn control(&mut self, request_id: &str, request: Value) -> Result<Value> {
        self.write(
            &json!({"type": "control_request", "request_id": request_id, "request": request}),
        )
        .await?;
        self.read_until(|v| {
            text(v, "type") == Some("control_response")
                && v.pointer("/response/request_id").and_then(Value::as_str) == Some(request_id)
        })
        .await
    }
}

async fn claude(program: &Path, env: &AgentEnv) -> Result<Probe> {
    let models = async {
        let (_conn, reply) = Conn::claude_open(program, env).await?;
        Ok::<_, Error>(claude_models(
            reply.pointer("/response/response").unwrap_or(&Value::Null),
        ))
    };
    let status = async {
        let mut conn = Conn::open(
            Provider::Claude,
            program,
            &["auth".into(), "status".into()],
            env,
        )
        .await?;
        let mut out = String::new();
        // Pretty-printed JSON over several lines: read it whole, with a ceiling.
        conn.lines.read_all(&mut out).await?;
        Ok::<_, Error>(claude_status(&out))
    };
    let (models, status) = tokio::join!(models, status);
    let status = status?;
    Ok(Probe {
        logged_in: status.as_ref().is_some_and(|s| s.logged_in),
        models: models?,
        email: status.as_ref().and_then(|s| s.email.clone()),
        plan: status.and_then(|s| s.plan),
    })
}

pub(crate) fn claude_models(response: &Value) -> Vec<ModelInfo> {
    response
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("overflow").and_then(Value::as_bool) != Some(true))
        .filter(|m| m.get("default").and_then(Value::as_bool) != Some(true))
        .filter(|m| text(m, "value") != Some("default"))
        .filter_map(|m| {
            let efforts = m
                .get("supportedEffortLevels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| e.as_str().map(str::to_owned))
                .collect();
            Some(model_info(
                text(m, "value")?,
                text(m, "displayName").unwrap_or_else(|| text(m, "value").unwrap_or("")),
                text(m, "description").unwrap_or(""),
                efforts,
                None,
            ))
        })
        .collect()
}

async fn codex(program: &Path, env: &AgentEnv) -> Result<Probe> {
    let mut conn = Conn::codex_open(program, env).await?;
    let mut id = 1;
    if let Some(key) = &env.api_key {
        id += 1;
        conn.rpc(
            id,
            "account/login/start",
            json!({"type": "apiKey", "apiKey": key.expose()}),
        )
        .await?;
    }
    id += 1;
    let account = conn
        .rpc(id, "account/read", json!({"refreshToken": false}))
        .await?;
    let logged_in = account.get("account").is_some_and(|a| !a.is_null());
    let (email, plan) = codex_identity(&account);
    let mut models = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        id += 1;
        let page = conn
            .rpc(
                id,
                "model/list",
                json!({"cursor": cursor, "limit": 100, "includeHidden": false}),
            )
            .await?;
        models.extend(codex_models(&page));
        cursor = text(&page, "nextCursor").map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(Probe {
        logged_in,
        models,
        email,
        plan,
    })
}

pub(crate) fn codex_models(page: &Value) -> Vec<ModelInfo> {
    page.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("hidden").and_then(Value::as_bool) != Some(true))
        .filter_map(|m| {
            let efforts = m
                .get("supportedReasoningEfforts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| text(e, "reasoningEffort").map(str::to_owned))
                .collect();
            let id = text(m, "model").or_else(|| text(m, "id"))?;
            Some(model_info(
                id,
                text(m, "displayName").unwrap_or(id),
                text(m, "description").unwrap_or(""),
                efforts,
                text(m, "defaultReasoningEffort").map(str::to_owned),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_status_reads_email_and_plan() {
        let out = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"ana@example.com",
            "subscriptionType":"pro","planTier":"max"}"#;
        let s = claude_status(out).unwrap();
        assert!(s.logged_in);
        assert_eq!(s.email.as_deref(), Some("ana@example.com"));
        assert_eq!(s.plan.as_deref(), Some("pro"));
        // The tier is the fallback when the subscription type is missing.
        let s = claude_status(r#"{"loggedIn":true,"planTier":"max"}"#).unwrap();
        assert_eq!(s.plan.as_deref(), Some("max"));
        assert_eq!(s.email, None);
    }

    #[test]
    fn untrusted_identity_is_cleaned_or_dropped() {
        let long = "x".repeat(1000);
        let out = json!({"loggedIn": true, "email": format!("a\u{1b}[31m@example.com\n{long}"),
            "subscriptionType": "  "});
        let s = claude_status(&out.to_string()).unwrap();
        let email = s.email.unwrap();
        assert!(email.starts_with("a[31m@example.com"));
        assert!(!email.contains(char::is_control));
        assert_eq!(email.chars().count(), MAX_EMAIL);
        assert_eq!(s.plan, None, "blank is nothing");
        for odd in [
            json!(5),
            json!(["a@example.com"]),
            json!({"a": 1}),
            json!(null),
        ] {
            let s = claude_status(
                &json!({"loggedIn": false, "email": odd, "planTier": odd}).to_string(),
            )
            .unwrap();
            assert_eq!((s.email, s.plan), (None, None));
        }
        assert!(claude_status("not json").is_none());
        assert!(claude_status(r#"{"email":"a@example.com"}"#).is_none());
    }

    #[test]
    fn codex_identity_reads_a_chatgpt_account_and_ignores_the_rest() {
        let chatgpt =
            json!({"account": {"type": "chatgpt", "email": "bia@example.com", "planType": "plus"}});
        assert_eq!(
            codex_identity(&chatgpt),
            (Some("bia@example.com".into()), Some("plus".into()))
        );
        let key = json!({"account": {"type": "apiKey"}});
        assert_eq!(codex_identity(&key), (None, None));
        assert_eq!(codex_identity(&json!({"account": null})), (None, None));
        assert_eq!(codex_identity(&json!({"account": "x"})), (None, None));
        assert_eq!(codex_identity(&json!(null)), (None, None));
    }

    #[test]
    fn probe_debug_hides_the_email() {
        let probe = Probe {
            logged_in: true,
            models: Vec::new(),
            email: Some("ana@example.com".into()),
            plan: Some("pro".into()),
        };
        let shown = format!("{probe:?}");
        assert!(!shown.contains("ana@example.com"), "{shown}");
        assert!(shown.contains("pro"));
    }

    #[test]
    fn claude_models_drop_overflow_and_the_default_alias() {
        let fixture = include_str!("../../tests/fixtures/claude_write_with_permission.jsonl");
        let first: Value = serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
        let models = claude_models(first.pointer("/response/response").unwrap());
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["opus", "sonnet", "fable", "haiku"]);
        assert_eq!(models[0].name, "Opus 5.5");
        assert_eq!(models[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
    }

    #[test]
    fn codex_models_skip_hidden_ones_and_keep_the_default_effort() {
        let fixture = include_str!("../../tests/fixtures/codex_write_with_approval.jsonl");
        let mut page: Value = serde_json::from_str(fixture.lines().nth(1).unwrap()).unwrap();
        let mut result = page["result"].take();
        result["data"][1]["hidden"] = serde_json::json!(true);
        let models = codex_models(&result);
        assert_eq!(models.len(), 8);
        assert_eq!(models[0].id, "gpt-6.3-astra");
        assert_eq!(models[0].default_effort.as_deref(), Some("low"));
        assert!(models[0].efforts.contains(&"persistent".to_owned()));
    }
}
