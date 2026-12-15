//! Cliente JSON-RPC do daemon com reconexão automática.
//!
//! Um supervisor mantém a conexão: se ela cair, falha só as chamadas que já
//! tinham sido enviadas (o daemon pode ou não tê-las executado), tenta
//! reconectar com backoff — reiniciando o `apexd` se necessário — e envia as
//! chamadas que ficaram na fila durante a queda.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use apex_protocol::{Request, ServerMessage};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

type Reply = oneshot::Sender<Result<Value, String>>;
type Pending = Arc<Mutex<HashMap<u64, Reply>>>;

pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const BACKOFF_MIN: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(5);
/// Tenta (re)iniciar o daemon a cada N falhas seguidas de conexão.
const SPAWN_EVERY: u32 = 10;

/// Estado da conexão, repassado à UI.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnState {
    Connected,
    Disconnected { error: String },
}

/// Como abrir uma conexão e iniciar o daemon (abstraído para testes).
pub trait Connector: Send + Sync + 'static {
    type Stream: AsyncRead + AsyncWrite + Send + 'static;
    fn connect(&self) -> impl Future<Output = std::io::Result<Self::Stream>> + Send;
    fn spawn_daemon(&self) -> Result<(), String>;
}

pub struct DaemonClient {
    next: AtomicU64,
    out: mpsc::Sender<(u64, String)>,
    pending: Pending,
}

impl DaemonClient {
    /// Inicia o supervisor e retorna imediatamente; chamadas feitas antes da
    /// primeira conexão ficam na fila.
    pub fn start<C: Connector>(
        connector: C,
        on_note: impl Fn(Value) + Send + Sync + 'static,
        on_state: impl Fn(ConnState) + Send + Sync + 'static,
    ) -> Self {
        let (out, out_rx) = mpsc::channel(256);
        let pending: Pending = Default::default();
        tokio::spawn(supervise(
            connector,
            out_rx,
            pending.clone(),
            Arc::new(on_note),
            Arc::new(on_state),
        ));
        Self {
            next: AtomicU64::new(1),
            out,
            pending,
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let line =
            serde_json::to_string(&Request::new(id, method, params)).map_err(|e| e.to_string())?;
        // Recusa localmente: enviar faria o daemon rejeitar e fechar a conexão.
        check_size(&line)?;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if self.out.send((id, line)).await.is_err() {
            self.pending.lock().await.remove(&id);
            return Err("cliente do apexd encerrado".into());
        }
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("resposta descartada".into()),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(format!("timeout em {method}"))
            }
        }
    }
}

async fn supervise<C: Connector>(
    connector: C,
    mut out_rx: mpsc::Receiver<(u64, String)>,
    pending: Pending,
    on_note: Arc<dyn Fn(Value) + Send + Sync>,
    on_state: Arc<dyn Fn(ConnState) + Send + Sync>,
) {
    let mut backoff = BACKOFF_MIN;
    let mut failures: u32 = 0;
    loop {
        // Cliente descartado e nada pendente na fila: encerra o supervisor.
        if out_rx.is_closed() && out_rx.is_empty() {
            return;
        }
        let stream = match connector.connect().await {
            Ok(s) => s,
            Err(e) => {
                let mut error = format!("não foi possível conectar ao apexd: {e}");
                if failures.is_multiple_of(SPAWN_EVERY) {
                    if let Err(spawn_err) = connector.spawn_daemon() {
                        error = spawn_err;
                    }
                }
                failures += 1;
                on_state(ConnState::Disconnected { error });
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            }
        };
        failures = 0;
        backoff = BACKOFF_MIN;
        on_state(ConnState::Connected);

        let mut sent = HashSet::new();
        let reason = run_session(stream, &mut out_rx, &pending, &mut sent, &*on_note).await;
        let Some(reason) = reason else { return }; // cliente encerrado

        // Só as chamadas já enviadas falham: as que estão na fila serão
        // enviadas na próxima conexão (não houve execução dupla).
        let mut p = pending.lock().await;
        for id in sent {
            if let Some(tx) = p.remove(&id) {
                let _ = tx.send(Err(format!(
                    "conexão com apexd perdida durante a chamada: {reason}"
                )));
            }
        }
        drop(p);
        on_state(ConnState::Disconnected { error: reason });
    }
}

/// Roda uma conexão até ela cair. `None` = o cliente foi encerrado.
async fn run_session<S: AsyncRead + AsyncWrite + Send + 'static>(
    stream: S,
    out_rx: &mut mpsc::Receiver<(u64, String)>,
    pending: &Pending,
    sent: &mut HashSet<u64>,
    on_note: &(dyn Fn(Value) + Send + Sync),
) -> Option<String> {
    let (rd, mut wr) = tokio::io::split(stream);
    let mut lines = BufReader::new(rd).lines();
    loop {
        tokio::select! {
            msg = out_rx.recv() => {
                let (id, line) = msg?;
                // Registra antes de escrever: uma escrita parcial também conta como enviada.
                sent.insert(id);
                if let Err(e) = write_line(&mut wr, &line).await {
                    return Some(e.to_string());
                }
            }
            line = lines.next_line() => match line {
                Ok(Some(l)) => dispatch(&l, pending, sent, on_note).await,
                Ok(None) => return Some("apexd fechou a conexão".into()),
                Err(e) => return Some(e.to_string()),
            },
        }
    }
}

async fn write_line<W: AsyncWrite + Unpin>(wr: &mut W, line: &str) -> std::io::Result<()> {
    wr.write_all(line.as_bytes()).await?;
    wr.write_all(b"\n").await?;
    wr.flush().await
}

async fn dispatch(
    line: &str,
    pending: &Pending,
    sent: &mut HashSet<u64>,
    on_note: &(dyn Fn(Value) + Send + Sync),
) {
    match serde_json::from_str::<ServerMessage>(line) {
        Ok(ServerMessage::Response(r)) => {
            sent.remove(&r.id);
            if let Some(tx) = pending.lock().await.remove(&r.id) {
                let _ = tx.send(match r.error {
                    // códigos de aplicação viajam no texto como "[código] msg" para a UI distinguir
                    Some(e) if (-32099..=-32000).contains(&e.code) => {
                        Err(format!("[{}] {}", e.code, e.message))
                    }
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

fn check_size(line: &str) -> Result<(), String> {
    if line.len() > apex_protocol::MAX_MESSAGE_BYTES {
        return Err(format!(
            "mensagem de {} bytes excede o limite de {} bytes",
            line.len(),
            apex_protocol::MAX_MESSAGE_BYTES
        ));
    }
    Ok(())
}

// ---------- conector real (socket/pipe local + binário apexd) ----------

pub struct LocalDaemon {
    endpoint: String,
}

impl LocalDaemon {
    pub fn new() -> Self {
        Self {
            endpoint: apex_platform::ipc_endpoint(),
        }
    }
}

/// Binário do daemon: `APEXD_BIN`, ao lado do executável, ou no PATH.
fn daemon_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("APEXD_BIN") {
        return Some(PathBuf::from(p));
    }
    let name = if cfg!(windows) { "apexd.exe" } else { "apexd" };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    apex_platform::find_executable("apexd")
}

impl Connector for LocalDaemon {
    #[cfg(unix)]
    type Stream = tokio::net::UnixStream;
    #[cfg(windows)]
    type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

    #[allow(clippy::manual_async_fn)]
    fn connect(&self) -> impl Future<Output = std::io::Result<Self::Stream>> + Send {
        async move {
            #[cfg(unix)]
            {
                tokio::net::UnixStream::connect(&self.endpoint).await
            }
            #[cfg(windows)]
            {
                tokio::net::windows::named_pipe::ClientOptions::new().open(&self.endpoint)
            }
        }
    }

    fn spawn_daemon(&self) -> Result<(), String> {
        let bin = daemon_binary().ok_or("binário apexd não encontrado (defina APEXD_BIN)")?;
        // Se outro apexd já estiver vivo, o novo sai sozinho sem roubar o socket.
        let mut child = std::process::Command::new(&bin)
            .stdin(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("falha ao iniciar {}: {e}", bin.display()))?;
        // Recolhe o processo quando terminar, para não deixar zumbi.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::{UnixListener, UnixStream};

    #[test]
    fn rejects_only_messages_above_limit() {
        let max = apex_protocol::MAX_MESSAGE_BYTES;
        assert!(check_size(&"a".repeat(max)).is_ok());
        assert!(check_size(&"a".repeat(max + 1))
            .unwrap_err()
            .contains("excede"));
    }

    struct TestConn {
        path: PathBuf,
        spawns: Arc<AtomicUsize>,
    }

    impl Connector for TestConn {
        type Stream = UnixStream;
        #[allow(clippy::manual_async_fn)]
        fn connect(&self) -> impl Future<Output = std::io::Result<UnixStream>> + Send {
            async move { UnixStream::connect(&self.path).await }
        }
        fn spawn_daemon(&self) -> Result<(), String> {
            self.spawns.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// Servidor falso: responde `{"echo": method}` a cada requisição.
    /// Se `drop_on` for recebido, fecha a conexão sem responder.
    async fn serve_one(listener: &UnixListener, drop_on: Option<&str>) -> Vec<String> {
        let (s, _) = listener.accept().await.unwrap();
        let (rd, mut wr) = tokio::io::split(s);
        let mut lines = BufReader::new(rd).lines();
        let mut seen = vec![];
        while let Ok(Some(l)) = lines.next_line().await {
            let req: Request = serde_json::from_str(&l).unwrap();
            seen.push(req.method.clone());
            if Some(req.method.as_str()) == drop_on {
                return seen;
            }
            let resp = json!({"jsonrpc":"2.0","id":req.id,"result":{"echo":req.method}});
            wr.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
        }
        seen
    }

    fn client(
        path: &Path,
    ) -> (
        DaemonClient,
        Arc<AtomicUsize>,
        Arc<std::sync::Mutex<Vec<ConnState>>>,
    ) {
        let spawns = Arc::new(AtomicUsize::new(0));
        let states = Arc::new(std::sync::Mutex::new(vec![]));
        let st = states.clone();
        let c = DaemonClient::start(
            TestConn {
                path: path.to_path_buf(),
                spawns: spawns.clone(),
            },
            |_| {},
            move |s| st.lock().unwrap().push(s),
        );
        (c, spawns, states)
    }

    #[tokio::test]
    async fn reconnects_after_drop_and_fails_only_inflight_call() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (c, _, states) = client(&path);

        let server = tokio::spawn(async move {
            // 1ª conexão: responde ping e cai ao receber "boom"
            let first = serve_one(&listener, Some("boom")).await;
            // 2ª conexão: responde normalmente
            let second = serve_one(&listener, None).await;
            (first, second)
        });

        assert_eq!(
            c.call("ping", Value::Null).await.unwrap(),
            json!({"echo":"ping"})
        );
        let err = c.call("boom", Value::Null).await.unwrap_err();
        assert!(err.contains("perdida"), "{err}");
        // depois da queda, a próxima chamada passa pela nova conexão
        let r = tokio::time::timeout(Duration::from_secs(5), c.call("depois", Value::Null))
            .await
            .expect("não reconectou");
        assert_eq!(r.unwrap(), json!({"echo":"depois"}));

        drop(c); // encerra o cliente -> 2ª conexão fecha
        let (first, second) = server.await.unwrap();
        assert_eq!(first, ["ping", "boom"]);
        assert_eq!(
            second,
            ["depois"],
            "a chamada que falhou não pode ser reenviada"
        );
        let s = states.lock().unwrap();
        assert!(matches!(s.first(), Some(ConnState::Connected)));
        assert!(s
            .iter()
            .any(|x| matches!(x, ConnState::Disconnected { .. })));
        assert!(matches!(s.last(), Some(ConnState::Connected)));
    }

    #[tokio::test]
    async fn queues_calls_while_daemon_is_down_and_spawns_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.sock");
        let (c, spawns, _) = client(&path); // ainda não há servidor
        let call = tokio::spawn(async move {
            let r = c.call("cedo", Value::Null).await;
            (r, c)
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            spawns.load(Ordering::SeqCst) >= 1,
            "deveria tentar iniciar o apexd"
        );

        let listener = UnixListener::bind(&path).unwrap();
        let server = tokio::spawn(async move { serve_one(&listener, None).await });
        let (r, c) = tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .expect("chamada na fila não foi entregue")
            .unwrap();
        assert_eq!(r.unwrap(), json!({"echo":"cedo"}));
        drop(c);
        assert_eq!(
            server.await.unwrap(),
            ["cedo"],
            "entregue exatamente uma vez"
        );
    }
}
