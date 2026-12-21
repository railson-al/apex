//! A shell on a pseudo terminal. The engine gives the output channel when it opens
//! the terminal, so nothing printed before the UI subscribes is lost.
//!
//! Threads: one blocks on reading the pty, one on writing it (a full input queue must
//! never stall the async runtime). Everything else is async tasks owned by `Terminal`.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::error::{Error, Result};
use crate::platform;

/// Output is sent at most this often...
const BATCH: Duration = Duration::from_millis(30);
/// ...or sooner when this much text is waiting.
const BATCH_BYTES: usize = 64 * 1024;
/// Raw chunks queued between the reader thread and the batching task. When full the
/// reader blocks, the pty fills and the program writing to it waits: memory stays flat.
const QUEUE_CHUNKS: usize = 16;
const IDLE: Duration = Duration::from_secs(600);
/// Time the shell gets to leave after SIGHUP before it is killed.
const GRACE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    Output(String),
    /// The last event: the shell ended, was closed, or sat idle.
    Closed,
}

pub struct Terminal {
    core: Arc<Core>,
    input: std_mpsc::SyncSender<Vec<u8>>,
    used: watch::Sender<Instant>,
    out: mpsc::Sender<TerminalEvent>,
    pump: Option<JoinHandle<()>>,
    idle: JoinHandle<()>,
}

struct Core {
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    shell: Option<u32>,
    dead: watch::Sender<bool>,
}

impl Core {
    fn is_dead(&self) -> bool {
        *self.dead.borrow()
    }

    /// The shell's group and whatever group owns the terminal right now.
    fn groups(&self) -> Vec<i32> {
        let foreground = self
            .master
            .lock()
            .ok()
            .and_then(|m| m.process_group_leader());
        let shell = self.shell.and_then(|p| i32::try_from(p).ok());
        // Jobs started with `&` have groups of their own, in the shell's session.
        let mut groups: Vec<i32> = shell
            .into_iter()
            .chain(foreground)
            .chain(shell.into_iter().flat_map(platform::session_groups))
            .collect();
        groups.sort_unstable();
        groups.dedup();
        groups
    }

    /// True when anything but the shell itself is running in its session: a program
    /// in front, or a job in the background.
    fn busy(&self) -> bool {
        let shell = self.shell.and_then(|p| i32::try_from(p).ok());
        self.groups().iter().any(|g| Some(*g) != shell)
    }

    fn signal(&self, kill: bool) {
        if self.is_dead() {
            return;
        }
        for group in self.groups() {
            platform::signal_process_group(group, kill);
        }
        if kill && let Ok(mut killer) = self.killer.lock() {
            killer.kill().ok();
        }
    }

    /// SIGHUP, as when a terminal window closes, then SIGKILL if it did not work.
    async fn terminate(self: &Arc<Self>) {
        let hup = self.clone();
        // Finding the session's groups reads /proc: not for the runtime's threads.
        tokio::task::spawn_blocking(move || hup.signal(false))
            .await
            .ok();
        let mut dead = self.dead.subscribe();
        if tokio::time::timeout(GRACE, dead.wait_for(|d| *d))
            .await
            .is_err()
        {
            let kill = self.clone();
            tokio::task::spawn_blocking(move || kill.signal(true))
                .await
                .ok();
        }
    }
}

impl Terminal {
    /// Starts the user's `$SHELL` as a login shell in `cwd`. Events go to `out`, which
    /// the engine bounds; a slow reader slows the shell down instead of using memory.
    pub async fn open(
        cwd: &Path,
        cols: u16,
        rows: u16,
        out: mpsc::Sender<TerminalEvent>,
    ) -> Result<Self> {
        Self::open_shell(&platform::default_shell(), cwd, cols, rows, out).await
    }

    /// Like `open`, with the shell chosen by the caller.
    pub async fn open_shell(
        shell: &Path,
        cwd: &Path,
        cols: u16,
        rows: u16,
        out: mpsc::Sender<TerminalEvent>,
    ) -> Result<Self> {
        Self::open_with(shell, cwd, cols, rows, out, IDLE).await
    }

    pub(crate) async fn open_with(
        shell: &Path,
        cwd: &Path,
        cols: u16,
        rows: u16,
        out: mpsc::Sender<TerminalEvent>,
        idle: Duration,
    ) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(size(cols, rows)?)
            .map_err(pty_error)?;
        let mut cmd = CommandBuilder::new(shell);
        cmd.arg("-l");
        cmd.cwd(cwd);
        // It is the user's own shell: no account variables are removed.
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PATH", platform::child_path().await);
        let child = pair.slave.spawn_command(cmd).map_err(pty_error)?;
        // Only the shell may hold the slave, or the reader never sees the end.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(pty_error)?;
        let mut writer = pair.master.take_writer().map_err(pty_error)?;
        let (dead, _) = watch::channel(false);
        let core = Arc::new(Core {
            killer: Mutex::new(child.clone_killer()),
            shell: child.process_id(),
            master: Mutex::new(pair.master),
            dead,
        });

        let (chunks_tx, chunks_rx) = mpsc::channel::<Vec<u8>>(QUEUE_CHUNKS);
        std::thread::Builder::new()
            .name("terminal-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 8192];
                // Any error is the end: Linux reports EIO when the shell is gone.
                while let Ok(n) = reader.read(&mut buf) {
                    let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
                        break;
                    };
                    if chunks_tx.blocking_send(chunk.to_vec()).is_err() {
                        break;
                    }
                }
            })?;
        let (input, input_rx) = std_mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::Builder::new()
            .name("terminal-writer".into())
            .spawn(move || {
                while let Ok(data) = input_rx.recv() {
                    if writer
                        .write_all(&data)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;

        let pump = tokio::spawn(pump(chunks_rx, out.clone(), child, core.clone()));
        let (used, used_rx) = watch::channel(Instant::now());
        let watched = core.clone();
        let idle_task = tokio::spawn(async move {
            let check = watched.clone();
            // Listing the session reads /proc: not for the runtime's threads.
            let busy = move || {
                let check = check.clone();
                async move {
                    tokio::task::spawn_blocking(move || check.busy())
                        .await
                        .unwrap_or(true)
                }
            };
            if wait_idle(used_rx, idle, busy).await {
                watched.terminate().await;
            }
        });
        Ok(Self {
            core,
            input,
            used,
            out,
            pump: Some(pump),
            idle: idle_task,
        })
    }

    /// Queues keystrokes for the shell. Fails when the shell is not reading them.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        self.used.send_replace(Instant::now());
        self.input.try_send(data.to_vec()).map_err(|e| match e {
            std_mpsc::TrySendError::Full(_) => Error::Invalid("terminal input is full".into()),
            std_mpsc::TrySendError::Disconnected(_) => Error::Invalid("terminal is closed".into()),
        })
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.used.send_replace(Instant::now());
        let master = self
            .core
            .master
            .lock()
            .map_err(|_| Error::Invalid("terminal lock poisoned".into()))?;
        master.resize(size(cols, rows)?).map_err(pty_error)
    }

    /// Stops the shell and everything it started in its groups, then waits for the
    /// last event to be sent.
    pub async fn close(mut self) {
        self.core.terminate().await;
        if let Some(pump) = self.pump.take() {
            let abort = pump.abort_handle();
            if tokio::time::timeout(Duration::from_secs(2), pump)
                .await
                .is_err()
            {
                // Something outside our groups still holds the terminal.
                abort.abort();
                self.out.send(TerminalEvent::Closed).await.ok();
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.idle.abort();
        self.core.signal(true);
    }
}

fn size(cols: u16, rows: u16) -> Result<PtySize> {
    if cols == 0 || rows == 0 {
        return Err(Error::Invalid("terminal size cannot be zero".into()));
    }
    Ok(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })
}

fn pty_error(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("terminal: {e}"))
}

/// Resolves when the terminal has gone unused for `idle` with nothing running in it,
/// or false when the owner is gone. A timer, not a poll: it wakes once per period.
async fn wait_idle(
    mut used: watch::Receiver<Instant>,
    idle: Duration,
    busy: impl AsyncFn() -> bool,
) -> bool {
    let mut deadline = *used.borrow() + idle;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => {
                if busy().await {
                    deadline = Instant::now() + idle;
                } else {
                    return true;
                }
            }
            changed = used.changed() => {
                if changed.is_err() {
                    return false;
                }
                deadline = *used.borrow_and_update() + idle;
            }
        }
    }
}

/// UTF-8 can arrive cut in the middle of a character: the unfinished tail waits in
/// `pending` for the next read. Bytes that are not UTF-8 become U+FFFD.
fn decode(pending: &mut Vec<u8>, new: &[u8], out: &mut String) {
    pending.extend_from_slice(new);
    let mut start = 0;
    loop {
        let rest = pending.get(start..).unwrap_or_default();
        match std::str::from_utf8(rest) {
            Ok(text) => {
                out.push_str(text);
                start = pending.len();
                break;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if let Ok(text) = std::str::from_utf8(rest.get(..valid).unwrap_or_default()) {
                    out.push_str(text);
                }
                start += valid;
                match e.error_len() {
                    Some(bad) => {
                        out.push('\u{FFFD}');
                        start += bad;
                    }
                    None => break,
                }
            }
        }
    }
    pending.drain(..start);
}

async fn pump(
    mut chunks: mpsc::Receiver<Vec<u8>>,
    out: mpsc::Sender<TerminalEvent>,
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    core: Arc<Core>,
) {
    let (mut pending, mut text) = (Vec::new(), String::new());
    'read: while let Some(chunk) = chunks.recv().await {
        decode(&mut pending, &chunk, &mut text);
        let deadline = Instant::now() + BATCH;
        while text.len() < BATCH_BYTES {
            match tokio::time::timeout_at(deadline, chunks.recv()).await {
                Ok(Some(chunk)) => decode(&mut pending, &chunk, &mut text),
                Ok(None) => {
                    flush(&out, &mut text).await;
                    break 'read;
                }
                Err(_) => break,
            }
        }
        if !flush(&out, &mut text).await {
            // Nobody listens any more.
            core.signal(true);
            break;
        }
    }
    if !pending.is_empty() {
        text.push('\u{FFFD}');
    }
    flush(&out, &mut text).await;
    // The reader saw the end, so the shell is leaving: collect it.
    tokio::task::spawn_blocking(move || child.wait()).await.ok();
    core.dead.send_replace(true);
    out.send(TerminalEvent::Closed).await.ok();
}

async fn flush(out: &mpsc::Sender<TerminalEvent>, text: &mut String) -> bool {
    text.is_empty()
        || out
            .send(TerminalEvent::Output(std::mem::take(text)))
            .await
            .is_ok()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn decode_keeps_a_split_character() {
        let (mut pending, mut out) = (Vec::new(), String::new());
        let bytes = "aé€😀b".as_bytes();
        for byte in bytes {
            decode(&mut pending, std::slice::from_ref(byte), &mut out);
        }
        assert_eq!(out, "aé€😀b");
        assert!(pending.is_empty());
    }

    #[test]
    fn decode_replaces_bad_bytes() {
        let (mut pending, mut out) = (Vec::new(), String::new());
        decode(&mut pending, b"a\xffb\xc3", &mut out);
        assert_eq!(out, "a\u{FFFD}b");
        assert_eq!(pending, [0xc3]);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_waits_for_use_and_for_running_programs() {
        let (tx, rx) = watch::channel(Instant::now());
        let busy = Arc::new(AtomicBool::new(true));
        let flag = busy.clone();
        let idle = tokio::spawn(wait_idle(rx, Duration::from_secs(600), async move || {
            flag.load(Ordering::Relaxed)
        }));
        // Use resets the timer: 9 + 9 minutes pass without it firing.
        tokio::time::advance(Duration::from_secs(540)).await;
        tx.send_replace(Instant::now());
        tokio::time::advance(Duration::from_secs(540)).await;
        assert!(!idle.is_finished());
        // The timer fires, a program is running, so it waits another period.
        tokio::time::advance(Duration::from_secs(120)).await;
        assert!(!idle.is_finished());
        busy.store(false, Ordering::Relaxed);
        tokio::time::advance(Duration::from_secs(601)).await;
        assert!(idle.await.is_ok_and(|fired| fired));
    }

    #[tokio::test]
    async fn a_quiet_shell_is_closed_when_idle_expires() {
        let (tx, mut rx) = mpsc::channel(64);
        let dir = std::env::temp_dir();
        let term = Terminal::open_with(
            Path::new("/bin/sh"),
            &dir,
            80,
            24,
            tx,
            Duration::from_millis(200),
        )
        .await
        .unwrap();
        while rx.recv().await != Some(TerminalEvent::Closed) {}
        drop(term);
    }

    #[tokio::test]
    async fn a_background_job_counts_as_running() {
        let (tx, mut rx) = mpsc::channel(64);
        let dir = std::env::temp_dir();
        let term = Terminal::open_shell(Path::new("/bin/sh"), &dir, 80, 24, tx)
            .await
            .unwrap();
        term.write(b"sleep 1000 &\necho up$((1+1))\n").unwrap();
        let mut seen = String::new();
        while !seen.contains("up2") {
            match rx.recv().await {
                Some(TerminalEvent::Output(text)) => seen.push_str(&text),
                other => panic!("{other:?}"),
            }
        }
        assert!(term.core.busy());
        term.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn idle_ends_when_the_owner_is_gone() {
        let (tx, rx) = watch::channel(Instant::now());
        let idle = tokio::spawn(wait_idle(rx, Duration::from_secs(600), async || false));
        drop(tx);
        assert!(idle.await.is_ok_and(|fired| !fired));
    }
}
