//! Detecção local de instalação/login das CLIs.

use std::path::Path;
use std::time::Duration;

use asaf_protocol::{AgentKind, AgentStatus, UsageTotals};

use crate::adapter_for;

pub fn logged_in(paths: &[std::path::PathBuf]) -> Option<bool> {
    if paths.is_empty() {
        return None;
    }
    Some(paths.iter().any(|p| p.is_file()))
}

pub async fn detect(kind: AgentKind, usage: UsageTotals) -> AgentStatus {
    let adapter = adapter_for(kind);
    let bin = asaf_platform::find_executable(adapter.binary());
    let version = match &bin {
        Some(p) => version_of(p).await,
        None => None,
    };
    let logged = logged_in(&adapter.credential_paths());
    AgentStatus {
        agent: kind,
        installed: bin.is_some(),
        binary_path: bin.map(|p| p.to_string_lossy().into_owned()),
        version,
        logged_in: logged,
        usage,
    }
}

async fn version_of(bin: &Path) -> Option<String> {
    let fut = tokio::process::Command::new(bin)
        .arg("--version")
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .ok()?
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
}
