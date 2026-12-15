//! Tudo que depende de sistema operacional fica aqui, atrás de `cfg`.
//! Linux é o alvo atual; Windows/macOS já têm os pontos de extensão.

use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "apex";

/// Diretório de dados do app (SQLite, logs).
/// Linux: `$XDG_DATA_HOME/apex`; macOS: `~/Library/Application Support/apex`;
/// Windows: `%APPDATA%\apex`. `APEX_DATA_DIR` sobrescreve.
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("APEX_DATA_DIR") {
        return PathBuf::from(p);
    }
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_NAME)
}

/// Endereço IPC do daemon. `APEX_SOCKET` sobrescreve.
/// - Unix: socket em `$XDG_RUNTIME_DIR/apex/apexd.sock` (fallback: data_dir).
/// - Windows: named pipe `\\.\pipe\apexd`.
pub fn ipc_endpoint() -> String {
    if let Ok(p) = std::env::var("APEX_SOCKET") {
        return p;
    }
    default_endpoint()
}

#[cfg(unix)]
fn default_endpoint() -> String {
    let base = dirs::runtime_dir().unwrap_or_else(data_dir).join(APP_NAME);
    base.join("apexd.sock").to_string_lossy().into_owned()
}

#[cfg(windows)]
fn default_endpoint() -> String {
    r"\\.\pipe\apexd".to_string()
}

/// Localiza um executável no PATH (equivalente a `which`).
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in_paths(name, std::env::split_paths(&path))
}

pub fn find_in_paths(name: &str, paths: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    for dir in paths {
        for candidate in executable_names(name) {
            let p = dir.join(&candidate);
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(windows)]
fn executable_names(name: &str) -> Vec<String> {
    vec![
        format!("{name}.exe"),
        format!("{name}.cmd"),
        name.to_string(),
    ]
}

#[cfg(not(windows))]
fn executable_names(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Home do usuário (para localizar credenciais das CLIs).
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_ends_with_app_name() {
        if std::env::var_os("APEX_DATA_DIR").is_none() {
            assert!(data_dir().ends_with(APP_NAME));
        }
    }

    #[cfg(unix)]
    #[test]
    fn finds_only_executable_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("tool");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            find_in_paths("tool", [dir.path().to_path_buf()].into_iter()),
            None
        );
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find_in_paths("tool", [dir.path().to_path_buf()].into_iter()),
            Some(exe)
        );
    }

    #[cfg(unix)]
    #[test]
    fn endpoint_is_socket_path() {
        if std::env::var_os("APEX_SOCKET").is_none() {
            assert!(ipc_endpoint().ends_with("apexd.sock"));
        }
    }
}
