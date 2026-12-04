//! Lista de modelos lida direto das CLIs (`codex debug models`, `opencode models`).

use std::time::Duration;

use asaf_protocol::{AgentKind, AgentModels, Effort, ModelInfo};
use serde_json::Value;

/// Argumentos que listam os modelos, se a CLI tiver esse comando.
pub fn list_args(kind: AgentKind) -> Option<&'static [&'static str]> {
    match kind {
        AgentKind::Codex => Some(&["debug", "models"]),
        AgentKind::Opencode => Some(&["models"]),
        AgentKind::Claude | AgentKind::Gemini => None,
    }
}

/// `codex debug models`: JSON `{models: [{slug, display_name, visibility, supported_reasoning_levels}]}`.
/// Só modelos visíveis no seletor; efforts desconhecidos para o app (ex.: `ultra`) são ignorados.
pub fn parse_codex(out: &str) -> Result<Vec<ModelInfo>, String> {
    let v: Value = serde_json::from_str(out.trim()).map_err(|e| format!("JSON inválido: {e}"))?;
    let arr = v["models"].as_array().ok_or("campo `models` ausente")?;
    let mut list = vec![];
    for m in arr {
        let Some(id) = m["slug"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if m["visibility"].as_str().is_some_and(|vis| vis != "list") {
            continue;
        }
        let label = m["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let efforts = m["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| serde_json::from_value::<Effort>(l["effort"].clone()).ok())
            .collect();
        list.push(ModelInfo {
            id: id.into(),
            label: label.into(),
            efforts,
            description: m["description"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Into::into),
        });
    }
    Ok(list)
}

/// `opencode models`: uma linha `provedor/modelo` por modelo.
pub fn parse_opencode(out: &str) -> Vec<ModelInfo> {
    out.lines()
        .map(str::trim)
        .filter(|l| {
            l.contains('/')
                && !l.starts_with('/')
                && !l.ends_with('/')
                && !l.contains(char::is_whitespace)
        })
        .map(|l| ModelInfo {
            id: l.into(),
            label: l.into(),
            efforts: vec![],
            description: None,
        })
        .collect()
}

/// Executa a CLI e interpreta a saída. Nunca falha: erros vão em `error` com lista vazia.
pub async fn list(kind: AgentKind, binary: &str, timeout: Duration) -> AgentModels {
    let res = match list_args(kind) {
        None => Err("esta CLI não lista modelos".to_string()),
        Some(args) => run(binary, args, timeout).await.and_then(|out| match kind {
            AgentKind::Codex => parse_codex(&out),
            _ => Ok(parse_opencode(&out)),
        }),
    };
    match res {
        Ok(models) if models.is_empty() => AgentModels {
            agent: kind,
            models,
            error: Some("nenhum modelo na saída".into()),
        },
        Ok(models) => AgentModels {
            agent: kind,
            models,
            error: None,
        },
        Err(e) => AgentModels {
            agent: kind,
            models: vec![],
            error: Some(e),
        },
    }
}

async fn run(binary: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    let fut = tokio::process::Command::new(binary)
        .args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| format!("{binary} não respondeu em {}s", timeout.as_secs()))?
        .map_err(|e| format!("falha ao executar {binary}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{binary} saiu com {}: {}", out.status, err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_keeps_visible_models_and_known_efforts() {
        let out = r#"{"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol","visibility":"list",
             "supported_reasoning_levels":[{"effort":"low"},{"effort":"max"},{"effort":"ultra"}]},
            {"slug":"interno","display_name":"X","visibility":"hide","supported_reasoning_levels":[]},
            {"slug":"gpt-5.5","visibility":"list"}
        ]}"#;
        let m = parse_codex(out).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].id, "gpt-6.2-sol");
        assert_eq!(m[0].label, "GPT-6.2-Sol");
        assert_eq!(m[0].efforts, vec![Effort::Low, Effort::Max]);
        assert_eq!(m[1].label, "gpt-5.5");
        assert!(parse_codex("não é json").is_err());
        assert!(parse_codex("{}").is_err());
    }

    #[test]
    fn opencode_reads_one_model_per_line() {
        let out = "ollama/gemma4:e2b\nopencode/big-pickle\n\nWARN algo deu errado\n/x\n";
        let ids: Vec<_> = parse_opencode(out).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["ollama/gemma4:e2b", "opencode/big-pickle"]);
    }

    #[tokio::test]
    async fn missing_binary_or_unsupported_cli_reports_error() {
        let r = list(
            AgentKind::Codex,
            "asaf-binario-inexistente",
            Duration::from_secs(5),
        )
        .await;
        assert!(r.models.is_empty() && r.error.is_some());
        let r = list(AgentKind::Claude, "claude", Duration::from_secs(5)).await;
        assert!(r.models.is_empty() && r.error.is_some());
    }
}
