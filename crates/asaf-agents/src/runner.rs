//! Executa um turno de agente e transmite eventos.

use std::process::Stdio;

use asaf_protocol::AgentEvent;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use crate::{AgentAdapter, CommandSpec};

/// Handle de um turno em execução.
pub struct RunHandle {
    pub events: mpsc::Receiver<AgentEvent>,
    pub cancel: oneshot::Sender<()>,
}

/// Inicia o processo; eventos chegam por `events`. Sempre termina com `Done`.
pub fn spawn(adapter: Box<dyn AgentAdapter>, spec: CommandSpec) -> RunHandle {
    let (tx, rx) = mpsc::channel(256);
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let mut child = match Command::new(&spec.program)
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = tx
                    .send(AgentEvent::Error {
                        message: format!("falha ao iniciar {}: {e}", spec.program),
                    })
                    .await;
                let _ = tx.send(AgentEvent::Done).await;
                return;
            }
        };
        let stdout = child.stdout.take().expect("stdout piped");
        let mut stderr = child.stderr.take().expect("stderr piped");
        let stderr_task = tokio::spawn(async move {
            let mut buf = String::new();
            let _ = stderr.read_to_string(&mut buf).await;
            buf
        });
        let mut lines = BufReader::new(stdout).lines();
        let mut saw_done = false;
        loop {
            tokio::select! {
                _ = &mut cancel_rx => {
                    let _ = child.kill().await;
                    let _ = tx.send(AgentEvent::Error { message: "cancelado".into() }).await;
                    break;
                }
                line = lines.next_line() => match line {
                    Ok(Some(l)) => {
                        for ev in adapter.parse_line(&l) {
                            saw_done |= ev == AgentEvent::Done;
                            if ev != AgentEvent::Done { let _ = tx.send(ev).await; }
                        }
                    }
                    _ => break,
                }
            }
        }
        let status = child.wait().await;
        let err = stderr_task.await.unwrap_or_default();
        if let Ok(st) = status {
            if !st.success() && !saw_done {
                let tail: String = err
                    .lines()
                    .rev()
                    .take(5)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                let _ = tx
                    .send(AgentEvent::Error {
                        message: format!("{} saiu com {st}: {tail}", spec.program),
                    })
                    .await;
            }
        }
        let _ = tx.send(AgentEvent::Done).await;
    });
    RunHandle {
        events: rx,
        cancel: cancel_tx,
    }
}
