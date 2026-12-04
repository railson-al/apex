//! Terminais embutidos: um shell por PTY, com a saída enviada como notificação.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use asaf_protocol::methods as m;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde_json::json;

pub struct Term {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

pub type Terms = Arc<Mutex<HashMap<String, Term>>>;

#[derive(Debug)]
pub enum TermError {
    NotFound,
    Io(String),
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(2, 500),
        cols: cols.clamp(2, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "powershell.exe".into()
            } else {
                "/bin/bash".into()
            }
        })
}

/// Abre um shell em `cwd`. `emit(method, params)` publica saída e término.
pub fn open(
    terms: &Terms,
    cwd: &Path,
    cols: u16,
    rows: u16,
    emit: impl Fn(&str, serde_json::Value) + Send + 'static,
) -> anyhow::Result<String> {
    let pair = native_pty_system().openpty(size(cols, rows))?;
    let mut cmd = CommandBuilder::new(shell());
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let id = format!("term-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    terms.lock().unwrap().insert(
        id.clone(),
        Term {
            master: pair.master,
            writer,
            child,
        },
    );

    let (tid, map) = (id.clone(), terms.clone());
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        // bytes de um caractere UTF-8 cortado entre duas leituras
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let valid = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => pending.len(), // byte inválido: segue com substituição
                    };
                    let data = String::from_utf8_lossy(&pending[..valid]).into_owned();
                    pending.drain(..valid);
                    if !data.is_empty() {
                        emit(m::EV_TERM_OUTPUT, json!({ "id": tid, "data": data }));
                    }
                }
            }
        }
        if let Some(mut t) = map.lock().unwrap().remove(&tid) {
            let _ = t.child.wait();
        }
        emit(m::EV_TERM_EXIT, json!({ "id": tid }));
    });
    Ok(id)
}

pub fn write(terms: &Terms, id: &str, data: &[u8]) -> Result<(), TermError> {
    let mut map = terms.lock().unwrap();
    let t = map.get_mut(id).ok_or(TermError::NotFound)?;
    t.writer
        .write_all(data)
        .and_then(|_| t.writer.flush())
        .map_err(|e| TermError::Io(e.to_string()))
}

pub fn resize(terms: &Terms, id: &str, cols: u16, rows: u16) -> Result<(), TermError> {
    let map = terms.lock().unwrap();
    let t = map.get(id).ok_or(TermError::NotFound)?;
    t.master
        .resize(size(cols, rows))
        .map_err(|e| TermError::Io(e.to_string()))
}

/// Mata o shell; a thread de leitura recebe EOF e publica `term.exit`.
pub fn close(terms: &Terms, id: &str) {
    if let Some(t) = terms.lock().unwrap().get_mut(id) {
        let _ = t.child.kill();
    }
}
