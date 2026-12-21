//! Asks a provider how much of a subscription is used: Claude's `get_usage` control request
//! and Codex's `account/rateLimits/read`. Both answers are untrusted, so every field is
//! optional, odd values are dropped, and the list is bounded.

use std::path::Path;

use serde_json::{Value, json};

use super::AgentEnv;
use super::io::text;
use super::probe::{Conn, clean, within_timeout};
use crate::error::Result;
use crate::model::{Millis, Provider, UsageKind, UsageWindow};

const CLAUDE_REQUEST: &str = "apex-usage";
/// The most windows kept: two main ones and a few models. A program that sends more is odd.
const MAX_WINDOWS: usize = 8;
const MAX_MODEL_NAME: usize = 40;
/// JSON-RPC: the program does not know the method (an older Codex).
const METHOD_NOT_FOUND: i64 = -32601;

/// Starts the program just long enough to ask, then kills it. 20 seconds at most. An empty
/// list means the program does not say (it is too old, or the plan has no limits).
pub async fn usage(provider: Provider, program: &Path, env: &AgentEnv) -> Result<Vec<UsageWindow>> {
    let run = async {
        match provider {
            Provider::Claude => claude(program, env).await,
            Provider::Codex => codex(program, env).await,
        }
    };
    within_timeout(run, env).await
}

async fn claude(program: &Path, env: &AgentEnv) -> Result<Vec<UsageWindow>> {
    let (mut conn, _) = Conn::claude_open(program, env).await?;
    let reply = conn
        .control(CLAUDE_REQUEST, json!({"subtype": "get_usage"}))
        .await?;
    Ok(claude_usage(&reply))
}

async fn codex(program: &Path, env: &AgentEnv) -> Result<Vec<UsageWindow>> {
    let mut conn = Conn::codex_open(program, env).await?;
    let reply = conn
        .request(2, "account/rateLimits/read", Value::Null)
        .await?;
    if let Some(error) = reply.get("error") {
        if error.get("code").and_then(Value::as_i64) == Some(METHOD_NOT_FOUND) {
            return Ok(Vec::new());
        }
        return Err(crate::error::Error::Agent(format!(
            "account/rateLimits/read: {}",
            text(error, "message").unwrap_or("failed")
        )));
    }
    Ok(codex_usage(reply.get("result").unwrap_or(&Value::Null)))
}

/// 0 to 100 from whatever number the program sent; anything else is nothing.
fn percent(value: Option<&Value>) -> Option<f64> {
    let n = value?.as_f64().filter(|n| n.is_finite())?;
    Some(n.clamp(0.0, 100.0))
}

fn push(out: &mut Vec<UsageWindow>, window: UsageWindow) {
    let repeated = out.iter().any(|w| w.kind == window.kind);
    if !repeated && out.len() < MAX_WINDOWS {
        out.push(window);
    }
}

/// The reply of a `get_usage` control request, whole (`type: control_response`). A reply
/// that is an error (an older program), or that says nothing, gives no windows.
pub(crate) fn claude_usage(reply: &Value) -> Vec<UsageWindow> {
    let response = reply.get("response").unwrap_or(&Value::Null);
    if text(response, "subtype") != Some("success") {
        return Vec::new();
    }
    let body = response.get("response").unwrap_or(&Value::Null);
    if body.get("rate_limits_available").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let limits = body.get("rate_limits").unwrap_or(&Value::Null);
    let mut out = Vec::new();
    // `limits` is the richer list: it also has the weekly limit of a model.
    for item in limits
        .get("limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = match text(item, "kind") {
            Some("session") => Some(UsageKind::FiveHours),
            Some("weekly_all") => Some(UsageKind::Week),
            Some("weekly_scoped") => {
                clean(item.pointer("/scope/model/display_name"), MAX_MODEL_NAME)
                    .map(|name| UsageKind::WeekOfModel { name })
            }
            _ => None,
        };
        if let (Some(kind), Some(used_percent)) = (kind, percent(item.get("percent"))) {
            push(
                &mut out,
                UsageWindow {
                    kind,
                    used_percent,
                    resets_at: time(item.get("resets_at")),
                },
            );
        }
    }
    // Older shape: one object per window, `utilization_precise` when there is one.
    for (key, kind) in [
        ("five_hour", UsageKind::FiveHours),
        ("seven_day", UsageKind::Week),
    ] {
        let window = limits.get(key).unwrap_or(&Value::Null);
        let used = percent(window.get("utilization_precise"))
            .or_else(|| percent(window.get("utilization")));
        if let Some(used_percent) = used {
            push(
                &mut out,
                UsageWindow {
                    kind,
                    used_percent,
                    resets_at: time(window.get("resets_at")),
                },
            );
        }
    }
    sorted(out)
}

/// Five hours first, then the week, then the models in the order they came.
fn sorted(mut windows: Vec<UsageWindow>) -> Vec<UsageWindow> {
    windows.sort_by_key(|w| match w.kind {
        UsageKind::FiveHours => 0,
        UsageKind::Week => 1,
        UsageKind::WeekOfModel { .. } => 2,
    });
    windows
}

fn time(value: Option<&Value>) -> Option<Millis> {
    crate::git::parse_time(value?.as_str()?)
}

/// The result of Codex's `account/rateLimits/read`. A window is told apart by its length
/// (300 minutes, 10080 minutes), not by where it is: a plan can have only the weekly one.
pub(crate) fn codex_usage(result: &Value) -> Vec<UsageWindow> {
    let limits = result.get("rateLimits").unwrap_or(&Value::Null);
    let mut out = Vec::new();
    for (key, fallback) in [
        ("primary", UsageKind::FiveHours),
        ("secondary", UsageKind::Week),
    ] {
        let window = limits.get(key).unwrap_or(&Value::Null);
        let Some(used_percent) = percent(window.get("usedPercent")) else {
            continue;
        };
        let kind = match window.get("windowDurationMins").and_then(Value::as_i64) {
            Some(minutes) if (1..=12 * 60).contains(&minutes) => UsageKind::FiveHours,
            Some(minutes) if (6 * 24 * 60..=8 * 24 * 60).contains(&minutes) => UsageKind::Week,
            // A length we have no word for (a monthly window, say) is not shown as another.
            Some(_) => continue,
            None => fallback,
        };
        let resets_at = window
            .get("resetsAt")
            .and_then(Value::as_i64)
            .filter(|s| *s > 0)
            .and_then(|s| s.checked_mul(1000));
        push(
            &mut out,
            UsageWindow {
                kind,
                used_percent,
                resets_at,
            },
        );
    }
    sorted(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(body: &Value) -> Value {
        json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": "apex-usage", "response": body}})
    }

    fn at(text: &str) -> Option<Millis> {
        crate::git::parse_time(text)
    }

    #[test]
    fn claude_reads_the_limits_list_with_the_weekly_limit_of_a_model() {
        let fixture = include_str!("../../tests/fixtures/claude_get_usage.json");
        let windows = claude_usage(&serde_json::from_str(fixture).unwrap());
        assert_eq!(
            windows,
            [
                UsageWindow {
                    kind: UsageKind::FiveHours,
                    used_percent: 2.0,
                    resets_at: at("2026-12-21T20:40:00Z"),
                },
                UsageWindow {
                    kind: UsageKind::Week,
                    used_percent: 20.0,
                    resets_at: at("2026-12-26T09:00:00Z"),
                },
                UsageWindow {
                    kind: UsageKind::WeekOfModel {
                        name: "Fable".into()
                    },
                    used_percent: 0.0,
                    resets_at: at("2026-12-26T09:00:00Z"),
                },
            ]
        );
    }

    #[test]
    fn claude_falls_back_to_the_objects_of_each_window() {
        let windows = claude_usage(&reply(&json!({"rate_limits": {
            "five_hour": {"utilization": 2, "utilization_precise": 1.2, "resets_at": "2026-12-21T17:40:00-03:00"},
            "seven_day": {"utilization": 20, "resets_at": null},
            "seven_day_opus": null}})));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].kind, UsageKind::FiveHours);
        assert!((windows[0].used_percent - 1.2).abs() < f64::EPSILON);
        assert_eq!(windows[0].resets_at, at("2026-12-21T20:40:00Z"));
        assert_eq!(windows[1].kind, UsageKind::Week);
        assert_eq!(windows[1].resets_at, None);
    }

    #[test]
    fn claude_says_nothing_when_the_program_does_not() {
        let error = json!({"type": "control_response", "response": {
            "subtype": "error", "request_id": "apex-usage", "error": "Unsupported control request"}});
        assert!(claude_usage(&error).is_empty());
        assert!(claude_usage(&reply(&json!({"rate_limits_available": false}))).is_empty());
        assert!(claude_usage(&reply(&json!({"rate_limits": null}))).is_empty());
        assert!(claude_usage(&reply(&json!({"rate_limits": {"limits": []}}))).is_empty());
        assert!(claude_usage(&json!(null)).is_empty());
        assert!(claude_usage(&json!("junk")).is_empty());
    }

    #[test]
    fn claude_junk_is_ignored_clamped_or_bounded() {
        let long = "x".repeat(500);
        let mut limits = vec![
            json!({"kind": "session", "percent": 250, "resets_at": "not a date"}),
            // The same window twice: the first one stays.
            json!({"kind": "session", "percent": 5}),
            json!({"kind": "weekly_all", "percent": "high"}),
            json!({"kind": "weekly_all", "percent": -4}),
            json!({"kind": "weekly_scoped", "percent": 3, "scope": null}),
            json!({"kind": "weekly_scoped", "percent": 7,
                "scope": {"model": {"display_name": format!("Fa\u{1b}[31mble\n{long}")}}}),
            json!({"kind": "monthly", "percent": 9}),
            json!(7),
            json!(null),
        ];
        for i in 0..20 {
            limits.push(json!({"kind": "weekly_scoped", "percent": i,
                "scope": {"model": {"display_name": format!("Model {i}")}}}));
        }
        let windows = claude_usage(&reply(&json!({"rate_limits": {"limits": limits}})));
        assert_eq!(windows.len(), MAX_WINDOWS);
        assert_eq!(windows[0].kind, UsageKind::FiveHours);
        assert!(
            (windows[0].used_percent - 100.0).abs() < f64::EPSILON,
            "clamped"
        );
        assert_eq!(windows[0].resets_at, None);
        assert_eq!(windows[1].kind, UsageKind::Week);
        assert!(windows[1].used_percent.abs() < f64::EPSILON, "clamped");
        let UsageKind::WeekOfModel { name } = &windows[2].kind else {
            panic!("{:?}", windows[2]);
        };
        assert!(!name.contains(char::is_control));
        assert_eq!(name.chars().count(), MAX_MODEL_NAME);
        assert!(name.starts_with("Fa[31mble"));
    }

    #[test]
    fn codex_reads_both_windows_and_converts_seconds() {
        let result = json!({"rateLimits": {
            "primary": {"usedPercent": 0, "windowDurationMins": 300, "resetsAt": 1_797_894_609},
            "secondary": {"usedPercent": 2, "windowDurationMins": 10080, "resetsAt": 1_798_337_804},
            "planType": "plus", "rateLimitReachedType": null}});
        let windows = codex_usage(&result);
        assert_eq!(
            windows,
            [
                UsageWindow {
                    kind: UsageKind::FiveHours,
                    used_percent: 0.0,
                    resets_at: Some(1_797_894_609_000),
                },
                UsageWindow {
                    kind: UsageKind::Week,
                    used_percent: 2.0,
                    resets_at: Some(1_798_337_804_000),
                },
            ]
        );
    }

    #[test]
    fn codex_tells_windows_by_length_and_tolerates_nulls_and_junk() {
        // Only a weekly window, in the primary place.
        let weekly = json!({"rateLimits": {
            "primary": {"usedPercent": 40.5, "windowDurationMins": 10080, "resetsAt": null},
            "secondary": null}});
        let windows = codex_usage(&weekly);
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].kind, UsageKind::Week);
        assert_eq!(windows[0].resets_at, None);
        // No length: the place says which it is.
        let bare = json!({"rateLimits": {"primary": {"usedPercent": 9}, "secondary": {"usedPercent": 99.9}}});
        assert_eq!(
            codex_usage(&bare)
                .iter()
                .map(|w| w.kind.clone())
                .collect::<Vec<_>>(),
            [UsageKind::FiveHours, UsageKind::Week]
        );
        // A length we do not know, a missing percent, a string, an absurd time.
        let odd = json!({"rateLimits": {
            "primary": {"usedPercent": 10, "windowDurationMins": 43200},
            "secondary": {"usedPercent": "lots", "windowDurationMins": 10080}}});
        assert!(codex_usage(&odd).is_empty());
        let time = json!({"rateLimits": {"primary": {"usedPercent": 500, "windowDurationMins": 300,
            "resetsAt": i64::MAX}}});
        let windows = codex_usage(&time);
        assert!((windows[0].used_percent - 100.0).abs() < f64::EPSILON);
        assert_eq!(windows[0].resets_at, None);
        for junk in [
            json!(null),
            json!({}),
            json!({"rateLimits": null}),
            json!("x"),
        ] {
            assert!(codex_usage(&junk).is_empty());
        }
    }
}
