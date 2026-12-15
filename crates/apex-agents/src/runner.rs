//! Executa um turno de agente e transmite eventos.

use std::process::Stdio;

use apex_protocol::AgentEvent;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use crate::{AgentAdapter, CommandSpec};

/// Handle de um turno em execução.
pub struct RunHandle {
    pub events: mpsc::Receiver<AgentEvent>,
    pub cancel: oneshot::Sender<()>,
}

/// O agente vira líder de um grupo de processos (para matar também as ferramentas
/// que ele abre) e, no Linux, recebe SIGKILL se o daemon morrer: sem isso um crash
/// deixaria o agente antigo editando a worktree enquanto a etapa é refeita.
/// (`PDEATHSIG` vale para a thread que criou o filho; as threads de trabalho do
/// runtime, que fazem o spawn, vivem tanto quanto o daemon.)
#[cfg(unix)]
fn isolate(cmd: &mut Command) {
    cmd.process_group(0);
    #[cfg(target_os = "linux")]
    // SAFETY: só chama `prctl`, que é seguro entre fork e exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn isolate(_cmd: &mut Command) {}

/// Mata o grupo de processos do agente (`pid` é também o id do grupo).
#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1) {
        // SAFETY: `kill` com pid negativo só sinaliza o grupo criado em `isolate`.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: Option<u32>) {}

/// Inicia o processo; eventos chegam por `events`. Sempre termina com `Done`.
pub fn spawn(adapter: Box<dyn AgentAdapter>, spec: CommandSpec) -> RunHandle {
    let (tx, rx) = mpsc::channel(256);
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        isolate(&mut command);
        let mut child = match command.spawn() {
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
                    kill_group(child.id());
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use apex_protocol::AgentKind;

    fn alive(pid: i32) -> bool {
        // SAFETY: sinal 0 só testa a existência do processo.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[tokio::test]
    async fn cancel_kills_tools_started_by_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let spec = CommandSpec {
            program: "sh".into(),
            args: vec![
                "-c".into(),
                format!("sleep 60 & echo $! > '{}'; wait", pidfile.display()),
            ],
            cwd: dir.path().to_path_buf(),
        };
        let mut h = spawn(crate::adapter_for(AgentKind::Claude), spec);
        let pid: i32 = loop {
            if let Some(p) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse().ok())
            {
                break p;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert!(alive(pid));
        h.cancel.send(()).unwrap();
        while h.events.recv().await.is_some() {}
        // o filho do agente (`sleep`) também morre
        for _ in 0..100 {
            if !alive(pid) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("ferramenta do agente sobreviveu ao cancelamento");
    }
}
