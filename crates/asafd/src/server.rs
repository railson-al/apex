use asaf_protocol::{Request, Response, RpcError};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::Daemon;

/// Atende uma conexão: requisições NDJSON → respostas + notificações push.
pub async fn handle_conn<S>(daemon: Daemon, stream: S)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (rd, mut wr) = tokio::io::split(stream);
    let (out_tx, mut out_rx) = mpsc::channel::<String>(256);
    let mut notes = daemon.subscribe();

    let writer = tokio::spawn(async move {
        loop {
            let line = tokio::select! {
                Some(l) = out_rx.recv() => l,
                n = notes.recv() => match n {
                    Ok(l) => l,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                else => break,
            };
            if wr.write_all(line.as_bytes()).await.is_err() || wr.write_all(b"\n").await.is_err() {
                break;
            }
            let _ = wr.flush().await;
        }
    });

    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let d = daemon.clone();
        let tx = out_tx.clone();
        tokio::spawn(async move {
            let resp = match serde_json::from_str::<Request>(&line) {
                Ok(req) => match d.handle(&req.method, req.params).await {
                    Ok(v) => Response::ok(req.id, v),
                    Err(e) => Response::err(req.id, e),
                },
                Err(e) => Response::err(0, RpcError::new(RpcError::PARSE, e.to_string())),
            };
            if let Ok(s) = serde_json::to_string(&resp) {
                let _ = tx.send(s).await;
            }
        });
    }
    drop(out_tx);
    writer.abort();
}

#[cfg(unix)]
pub async fn serve(daemon: Daemon, endpoint: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::path::Path::new(endpoint);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if path.exists() {
        // Outro daemon vivo? Então não roubamos o socket.
        if tokio::net::UnixStream::connect(path).await.is_ok() {
            anyhow::bail!("asafd já está rodando em {endpoint}");
        }
        std::fs::remove_file(path)?;
    }
    let listener = tokio::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(handle_conn(daemon.clone(), stream));
    }
}

#[cfg(windows)]
pub async fn serve(daemon: Daemon, endpoint: &str) -> anyhow::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(endpoint)?;
    loop {
        server.connect().await?;
        let conn = server;
        server = ServerOptions::new().create(endpoint)?;
        tokio::spawn(handle_conn(daemon.clone(), conn));
    }
}
