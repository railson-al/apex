//! Shell Tauri: ponte fina entre a webview e o daemon `apexd`.
//! Toda lógica vive no daemon — a UI do macOS (SwiftUI) fala o mesmo protocolo.

mod client;
mod memory;
mod open_url;

use std::sync::{Arc, Mutex};

use client::{ConnState, DaemonClient, LocalDaemon};
use serde_json::{json, Value};
use tauri::{Emitter, Manager, Url};

/// Último estado da conexão (a UI consulta ao iniciar, pois pode perder o 1º evento).
#[derive(Default, Clone)]
struct Connection(Arc<Mutex<Value>>);

fn state_json(s: &ConnState) -> Value {
    match s {
        ConnState::Connected => json!({"connected": true, "error": null}),
        ConnState::Disconnected { error } => json!({"connected": false, "error": error}),
    }
}

#[tauri::command]
async fn rpc(
    state: tauri::State<'_, DaemonClient>,
    method: String,
    params: Value,
) -> Result<Value, String> {
    state.call(&method, params).await
}

/// RAM usada pelo app (shell, webview e daemon), em bytes.
#[tauri::command]
fn app_memory(probe: tauri::State<'_, memory::MemoryProbe>) -> Value {
    probe.sample()
}

#[tauri::command]
fn connection_state(conn: tauri::State<'_, Connection>) -> Value {
    conn.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[tauri::command]
async fn open_external_url(url: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open_url::open(&url))
        .await
        .map_err(|e| e.to_string())?
}

/// Endereços do próprio app. Todo o resto é externo.
fn is_app_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        // `tauri.localhost` é a origem do app no Windows; a porta 1420 é o Vite em dev
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(dev) && url.host_str() == Some("localhost") && url.port() == Some(1420))
        }
        _ => false,
    }
}

/// A janela nunca sai do app: links externos (respostas dos agentes, PRs) abrem
/// no navegador do sistema e outros esquemas são ignorados.
fn external_links<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("external-links")
        .on_navigation(|_, url| {
            if is_app_url(url) {
                return true;
            }
            if matches!(url.scheme(), "http" | "https" | "mailto") {
                if let Err(e) = open::that_detached(url.as_str()) {
                    eprintln!("falha ao abrir {url}: {e}");
                }
            }
            false
        })
        .build()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(external_links())
        .plugin(tauri_plugin_dialog::init())
        .manage(memory::MemoryProbe::default())
        .setup(|app| {
            let conn = Connection(Arc::new(Mutex::new(
                json!({"connected": false, "error": null}),
            )));
            app.manage(conn.clone());
            let notes = app.handle().clone();
            let states = app.handle().clone();
            // block_on só para entrar no contexto do runtime: `start` não espera conectar.
            let client = tauri::async_runtime::block_on(async move {
                DaemonClient::start(
                    LocalDaemon::new(),
                    move |note| {
                        let _ = notes.emit("apex://notification", note);
                    },
                    move |s| {
                        let v = state_json(&s);
                        let mut cur = conn.0.lock().unwrap_or_else(|e| e.into_inner());
                        // evita inundar a UI com o mesmo erro a cada tentativa
                        if *cur != v {
                            *cur = v.clone();
                            drop(cur);
                            let _ = states.emit("apex://connection", v);
                        }
                    },
                )
            });
            app.manage(client);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            rpc,
            connection_state,
            app_memory,
            open_external_url
        ])
        .run(tauri::generate_context!())
        .expect("erro ao executar o app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_app_urls_stay_in_the_window() {
        let app = |u: &str| is_app_url(&Url::parse(u).unwrap());
        assert!(app("tauri://localhost/"));
        assert!(app("http://tauri.localhost/"));
        assert!(!app("https://github.com/a/b/pull/5"));
        assert!(!app("http://localhost:3000/"));
        assert!(!app("https://tauri.localhost.evil.com/"));
        assert!(!app("file:///etc/passwd"));
        assert!(!app("mailto:a@b.c"));
    }
}
