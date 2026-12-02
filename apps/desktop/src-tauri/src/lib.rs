//! Shell Tauri: ponte fina entre a webview e o daemon `asafd`.
//! Toda lógica vive no daemon — a UI do macOS (SwiftUI) fala o mesmo protocolo.

mod client;

use client::DaemonClient;
use serde_json::Value;
use tauri::{Emitter, Manager};

#[tauri::command]
async fn rpc(
    state: tauri::State<'_, DaemonClient>,
    method: String,
    params: Value,
) -> Result<Value, String> {
    state.call(&method, params).await
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            let client =
                tauri::async_runtime::block_on(DaemonClient::connect_or_spawn(move |note| {
                    let _ = handle.emit("asaf://notification", note);
                }))
                .map_err(|e| format!("não foi possível conectar ao asafd: {e}"))?;
            app.manage(client);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![rpc])
        .run(tauri::generate_context!())
        .expect("erro ao executar o app");
}
