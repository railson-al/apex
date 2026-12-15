use std::sync::Arc;

use apex_protocol::{Notification, Request, Response, RpcError};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Semaphore};

use crate::Daemon;

/// Tamanho máximo de uma mensagem (linha) — ver [`apex_protocol::MAX_MESSAGE_BYTES`].
pub const MAX_LINE_BYTES: usize = apex_protocol::MAX_MESSAGE_BYTES;
/// Requisições simultâneas por conexão; acima disso a leitura pausa (backpressure).
pub const MAX_INFLIGHT_PER_CONN: usize = 32;
/// Conexões simultâneas no daemon.
pub const MAX_CONNECTIONS: usize = 16;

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
                // None = leitor encerrou e todas as respostas em voo foram enviadas
                msg = out_rx.recv() => match msg { Some(l) => l, None => break },
                n = notes.recv() => match n {
                    Ok(l) => l,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        // Notificações foram descartadas: avisa o cliente para recarregar o estado.
                        tracing::warn!("cliente lento: {n} notificações descartadas");
                        match serde_json::to_string(&Notification::new(
                            apex_protocol::methods::EV_RESYNC,
                            serde_json::json!({ "dropped": n }),
                        )) {
                            Ok(l) => l,
                            Err(_) => continue,
                        }
                    }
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

    let mut reader = BufReader::new(rd);
    let inflight = Arc::new(Semaphore::new(MAX_INFLIGHT_PER_CONN));
    let mut buf = Vec::new();
    loop {
        buf.clear();
        // `take` limita quanto uma única linha pode crescer em memória.
        let n = match (&mut reader)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut buf)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if n > MAX_LINE_BYTES && buf.last() != Some(&b'\n') {
            // Responde com o id da requisição (se recuperável) para o cliente
            // conseguir falhar a chamada certa.
            let resp = Response::err(
                apex_protocol::sniff_request_id(&buf).unwrap_or(0),
                RpcError::new(
                    RpcError::INVALID_REQUEST,
                    format!("mensagem excede {MAX_LINE_BYTES} bytes"),
                ),
            );
            if let Ok(s) = serde_json::to_string(&resp) {
                let _ = out_tx.send(s).await;
            }
            break; // o resto da linha não é confiável: encerra a conexão
        }
        let line = String::from_utf8_lossy(&buf).into_owned();
        if line.trim().is_empty() {
            continue;
        }
        let Ok(permit) = inflight.clone().acquire_owned().await else {
            break;
        };
        let d = daemon.clone();
        let tx = out_tx.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let resp = match serde_json::from_str::<Request>(&line) {
                Ok(req) => match d.handle(&req.method, req.params).await {
                    Ok(v) => Response::ok(req.id, v),
                    Err(e) => Response::err(req.id, e),
                },
                Err(e) => Response::err(
                    apex_protocol::sniff_request_id(line.as_bytes()).unwrap_or(0),
                    RpcError::new(RpcError::PARSE, e.to_string()),
                ),
            };
            if let Ok(s) = serde_json::to_string(&resp) {
                let _ = tx.send(s).await;
            }
        });
    }
    drop(out_tx);
    // Espera respostas em voo saírem; depois disso, encerra o writer de qualquer jeito.
    let mut writer = writer;
    if tokio::time::timeout(std::time::Duration::from_secs(5), &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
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
            anyhow::bail!("apexd já está rodando em {endpoint}");
        }
        std::fs::remove_file(path)?;
    }
    let listener = tokio::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let conns = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let stream = match listener.accept().await {
            Ok((s, _)) => s,
            Err(e) => {
                // erros transitórios (ex.: EMFILE) não devem derrubar o daemon
                tracing::warn!("accept falhou: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(permit) = conns.clone().try_acquire_owned() else {
            tracing::warn!("limite de {MAX_CONNECTIONS} conexões atingido; recusando");
            drop(stream);
            continue;
        };
        let d = daemon.clone();
        tokio::spawn(async move {
            handle_conn(d, stream).await;
            drop(permit);
        });
    }
}

#[cfg(windows)]
pub async fn serve(daemon: Daemon, endpoint: &str) -> anyhow::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(endpoint)?;
    let conns = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        // Só abre nova instância do pipe quando há vaga (aplica MAX_CONNECTIONS).
        let permit = conns.clone().acquire_owned().await?;
        server.connect().await?;
        let conn = server;
        server = ServerOptions::new().create(endpoint)?;
        let d = daemon.clone();
        tokio::spawn(async move {
            handle_conn(d, conn).await;
            drop(permit);
        });
    }
}
