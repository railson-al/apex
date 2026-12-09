//! Somente URLs web; nunca interpreta o link como comando de shell.

use std::process::{Command, Stdio};

fn browser_command(value: &str) -> Result<Command, String> {
    let url = tauri::Url::parse(value).map_err(|_| "Link web inválido.".to_string())?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none() {
        return Err("Link web inválido.".into());
    }
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(url.as_str());
    Ok(command)
}

pub fn open(value: &str) -> Result<(), String> {
    let status = browser_command(value)?
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Não foi possível abrir o navegador: {e}"))?;
    if !status.success() {
        return Err("O navegador do sistema não pôde abrir o link.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_web_schemes_before_starting_process() {
        for value in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,x",
            "invalid",
        ] {
            assert!(browser_command(value).is_err());
        }
    }

    #[test]
    fn sends_the_entire_url_as_one_argument_without_shell_interpretation() {
        let url = "https://github.com/acme/app/pull/42?x=1&other=$value";
        let command = browser_command(url).unwrap();
        assert_eq!(command.get_args().collect::<Vec<_>>(), [url]);
    }
}
