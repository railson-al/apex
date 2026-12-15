//! Shell Tauri: ponte fina entre a webview e o daemon `apexd`.
//! Toda lógica vive no daemon — a UI do macOS (SwiftUI) fala o mesmo protocolo.

mod client;
mod memory;
mod open_url;

use std::sync::{Arc, Mutex};

use client::{ConnState, DaemonClient, LocalDaemon};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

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

pub fn run() {
    tauri::Builder::default()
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
