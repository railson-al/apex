//! Verificação de atualização das CLIs dos agentes (versão instalada × npm).

use std::time::Duration;

use asaf_protocol::{AgentKind, AgentUpdate};

/// Pacote npm de onde cada CLI é distribuída.
pub fn npm_package(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "@anthropic-ai/claude-code",
        AgentKind::Codex => "@openai/codex",
        AgentKind::Gemini => "@google/gemini-cli",
        AgentKind::Opencode => "opencode-ai",
    }
}

/// Extrai o primeiro `x.y.z` de uma saída de `--version`
/// (ex.: "2.0.14 (Claude Code)", "codex-cli 0.46.0").
pub fn parse_version(s: &str) -> Option<String> {
    s.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|t| t.trim_matches('.'))
        .find(|t| t.split('.').count() >= 2 && t.split('.').all(|p| !p.is_empty()))
        .map(str::to_string)
}

fn parts(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// `true` se `latest` for estritamente maior que `installed`.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    let (a, b) = (parts(latest), parts(installed));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Última versão publicada no npm (bloqueante, timeout curto).
pub fn latest_npm_version(package: &str) -> Result<String, String> {
    let url = format!("https://registry.npmjs.org/{package}/latest");
    let body = ureq::get(&url)
        .timeout(Duration::from_secs(6))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    v["version"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "resposta do npm sem versão".into())
}

/// Compara a versão instalada (saída de `--version`) com a mais recente.
/// Bloqueante: chame a partir de `spawn_blocking`.
pub fn check(kind: AgentKind, installed_raw: Option<&str>) -> AgentUpdate {
    let package = npm_package(kind);
    let installed = installed_raw.and_then(parse_version);
    let (latest, error) = match installed {
        // não instalada: não há o que atualizar, nem consulta
        None => (None, None),
        Some(_) => match latest_npm_version(package) {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        },
    };
    let update_available = matches!((&latest, &installed), (Some(l), Some(i)) if is_newer(l, i));
    AgentUpdate {
        agent: kind,
        installed_version: installed,
        latest_version: latest,
        update_available,
        update_command: format!("npm install -g {package}@latest"),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_version_output() {
        assert_eq!(parse_version("2.0.14 (Claude Code)").as_deref(), Some("2.0.14"));
        assert_eq!(parse_version("codex-cli 0.46.0").as_deref(), Some("0.46.0"));
        assert_eq!(parse_version("v0.9.1\n").as_deref(), Some("0.9.1"));
        assert_eq!(parse_version("opencode"), None);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("2.0.15", "2.0.14"));
        assert!(is_newer("1.1", "1.0.9"));
        assert!(!is_newer("2.0.14", "2.0.14"));
        assert!(!is_newer("1.0.0", "1.0"));
        assert!(!is_newer("0.9.0", "0.10.0"));
    }

    #[test]
    fn not_installed_skips_network() {
        let u = check(AgentKind::Codex, None);
        assert!(!u.update_available && u.latest_version.is_none() && u.error.is_none());
        assert_eq!(u.update_command, "npm install -g @openai/codex@latest");
    }
}
