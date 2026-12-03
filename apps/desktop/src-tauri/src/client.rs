use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use asaf_protocol::{Request, ServerMessage};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

pub struct DaemonClient {
    next: AtomicU64,
    out: mpsc::Sender<String>,
    pending: Pending,
}

/// Binário do daemon: `ASAFD_BIN`, ao lado do executável, ou no PATH.
fn daemon_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ASAFD_BIN") {
        return Some(PathBuf::from(p));
    }
    let name = if cfg!(windows) { "asafd.exe" } else { "asafd" };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    asaf_platform::find_executable("asafd")
}

#[cfg(unix)]
async fn connect(endpoint: &str) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(endpoint).await
}

#[cfg(windows)]
async fn connect(
    endpoint: &str,
) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint)
}

impl DaemonClient {
    pub async fn connect_or_spawn(
        on_note: impl Fn(Value) + Send + 'static,
    ) -> Result<Self, String> {
        let endpoint = asaf_platform::ipc_endpoint();
        let stream = match connect(&endpoint).await {
            Ok(s) => s,
            Err(_) => {
                let bin =
                    daemon_binary().ok_or("binário asafd não encontrado (defina ASAFD_BIN)")?;
                std::process::Command::new(&bin)
                    .stdin(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| format!("falha ao iniciar {}: {e}", bin.display()))?;
                let mut last = None;
                let mut found = None;
                for _ in 0..50 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    match connect(&endpoint).await {
                        Ok(s) => {
                            found = Some(s);
                            break;
                        }
                        Err(e) => last = Some(e),
                    }
                }
                found.ok_or_else(|| format!("asafd não respondeu: {last:?}"))?
            }
        };

        let (rd, mut wr) = tokio::io::split(stream);
        let (out, mut out_rx) = mpsc::channel::<String>(256);
        let pending: Pending = Default::default();

        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if wr.write_all(line.as_bytes()).await.is_err()
                    || wr.write_all(b"\n").await.is_err()
                {
                    break;
                }
            }
        });

        let p2 = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(rd).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<ServerMessage>(&line) {
                    Ok(ServerMessage::Response(r)) => {
                        if let Some(tx) = p2.lock().await.remove(&r.id) {
                            let _ = tx.send(match r.error {
                                Some(e) => Err(e.message),
                                None => Ok(r.result.unwrap_or(Value::Null)),
                            });
                        }
                    }
                    Ok(ServerMessage::Notification(n)) => {
                        on_note(serde_json::json!({"method": n.method, "params": n.params}))
                    }
                    Err(_) => {}
                }
            }
            // conexão caiu: falha todas as chamadas pendentes
            for (_, tx) in p2.lock().await.drain() {
                let _ = tx.send(Err("conexão com asafd perdida".into()));
            }
        });

        Ok(Self {
            next: AtomicU64::new(1),
            out,
            pending,
        })
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let line = match serde_json::to_string(&Request::new(id, method, params)) {
            Ok(l) => l,
            Err(e) => {
                self.pending.lock().await.remove(&id);
                return Err(e.to_string());
            }
        };
        // Recusa localmente: enviar faria o daemon rejeitar e fechar a conexão.
        if let Err(e) = check_size(&line) {
            self.pending.lock().await.remove(&id);
            return Err(e);
        }
        self.out
            .send(line)
            .await
            .map_err(|_| "conexão com asafd fechada".to_string())?;
        match tokio::time::timeout(Duration::from_secs(60), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("resposta descartada".into()),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(format!("timeout em {method}"))
            }
        }
    }
}

fn check_size(line: &str) -> Result<(), String> {
    if line.len() > asaf_protocol::MAX_MESSAGE_BYTES {
        return Err(format!(
            "mensagem de {} bytes excede o limite de {} bytes",
            line.len(),
            asaf_protocol::MAX_MESSAGE_BYTES
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_size;

    #[test]
    fn rejects_only_messages_above_limit() {
        let max = asaf_protocol::MAX_MESSAGE_BYTES;
        assert!(check_size(&"a".repeat(max)).is_ok());
        assert!(check_size(&"a".repeat(max + 1))
            .unwrap_err()
            .contains("excede"));
    }
}
