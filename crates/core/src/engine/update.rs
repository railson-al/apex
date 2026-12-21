//! What the user asks of the programs on demand: how much of a subscription is used, new
//! models, and the official updater. Nothing here runs by itself.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use super::project::program_version;
use super::{Engine, Inner, now_ms};
use crate::agent;
use crate::error::{Error, Result};
use crate::model::*;
use crate::platform::{ProcessTree, child_path, clean_env};

/// What is kept of each stream of the updater: the end, which is where it says why.
const TAIL_BYTES: usize = 16 * 1024;
const LINE_CHARS: usize = 300;
const KILL_GRACE: Duration = Duration::from_secs(2);

fn program_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
    }
}

/// Keeps `Inner::updating` set for one provider, and lets the agents waiting for a slot
/// go on when it is dropped, however that happens.
struct UpdateClaim {
    inner: Arc<Inner>,
    provider: Provider,
}

impl Drop for UpdateClaim {
    fn drop(&mut self) {
        self.inner.st().updating.remove(&self.provider);
        self.inner.sched.notify_one();
    }
}

impl Inner {
    /// Marks the provider as being updated. Checking that no agent works and marking happen
    /// under one lock, and the scheduler grants no slot of the provider while it is marked,
    /// so no agent starts in the middle of the update.
    fn claim_update(self: &Arc<Self>, provider: Provider) -> Result<UpdateClaim> {
        let mut st = self.st();
        if st.closing {
            return Err(Error::Invalid("the app is closing".into()));
        }
        if st.updating.contains(&provider) {
            return Err(Error::UpdateRunning);
        }
        if st
            .accounts
            .values()
            .any(|a| a.provider == provider && a.in_use > 0)
        {
            return Err(Error::AgentsRunning);
        }
        st.updating.insert(provider);
        Ok(UpdateClaim {
            inner: self.clone(),
            provider,
        })
    }
}

impl Engine {
    /// How much of the subscription the account has used. Asks the official program, on
    /// demand: nothing asks by itself. Fails for an API-key account (the provider bills
    /// those by use) and for an account that is not logged in. No windows means the
    /// provider does not say.
    ///
    /// The account's state is not touched, whatever the reading shows.
    pub async fn account_usage(&self, id: AccountId) -> Result<AccountUsage> {
        let inner = &self.inner;
        let account = inner.account(&id).ok_or(Error::NotFound("account"))?;
        if account.kind != AccountKind::Subscription {
            return Err(Error::Invalid(
                "usage by API key is billed by the provider".into(),
            ));
        }
        if !matches!(
            account.state,
            AccountState::Ready | AccountState::Limited { .. }
        ) {
            return Err(Error::Invalid("the account is not logged in".into()));
        }
        let program = inner.program(program_name(account.provider)).await?;
        let env = inner.accounts.env(&id).await?;
        let windows = agent::usage(account.provider, &program, &env).await?;
        Ok(AccountUsage {
            windows,
            read_at: now_ms(),
        })
    }

    /// Asks the program again which models each account of the provider (every provider
    /// when None) has. Returns when all are answered. An account that is not logged in is
    /// skipped; one the program does not answer keeps the models it had.
    pub async fn refresh_models(&self, provider: Option<Provider>) -> Result<()> {
        let inner = &self.inner;
        if inner.st().closing {
            return Err(Error::Invalid("the app is closing".into()));
        }
        refresh_provider_models(inner, provider).await;
        Ok(())
    }

    /// Runs the official updater (`claude update`, `codex update`), which checks for a new
    /// version and installs it in one step, then reads the programs again and refreshes the
    /// models of the provider.
    ///
    /// Refused while an agent of the provider works. While it runs no agent of the provider
    /// starts: those that are asked wait for their slot, as for a limit. One update per
    /// provider at a time. The updater is the user's own program with the normal
    /// environment minus every account variable; it is killed, tree and all, when it takes
    /// too long or the engine shuts down.
    pub async fn update_program(&self, provider: Provider) -> Result<ProgramUpdate> {
        let inner = &self.inner;
        let program = inner.program(program_name(provider)).await?;
        let claim = inner.claim_update(provider)?;
        let (tx, rx) = oneshot::channel();
        let task_inner = inner.clone();
        // The engine owns the task: shutdown ends it, and with it the updater's processes. A
        // caller that gives up does not leave the program half updated.
        let started = inner.spawn_task(move |_| async move {
            let result = run_update(task_inner, provider, program).await;
            drop(claim);
            let _ = tx.send(result);
        });
        if started.is_none() {
            return Err(Error::Invalid("the app is closing".into()));
        }
        rx.await
            .map_err(|_| Error::UpdateFailed("the update was stopped".into()))?
    }
}

async fn run_update(
    inner: Arc<Inner>,
    provider: Provider,
    program: std::path::PathBuf,
) -> Result<ProgramUpdate> {
    let before = program_version(&program).await;
    run_updater(&program, inner.opts.update_timeout).await?;
    inner.detect_programs().await;
    let name = program_name(provider);
    let after = inner
        .st()
        .programs
        .iter()
        .find(|p| p.name == name)
        .and_then(|p| p.version.clone());
    refresh_provider_models(&inner, Some(provider)).await;
    Ok(ProgramUpdate { before, after })
}

async fn refresh_provider_models(inner: &Arc<Inner>, provider: Option<Provider>) {
    let ids: Vec<AccountId> = inner
        .st()
        .accounts
        .values()
        .filter(|a| provider.is_none_or(|p| a.provider == p))
        .filter(|a| matches!(a.state, AccountState::Ready | AccountState::Limited { .. }))
        .map(|a| a.id.clone())
        .collect();
    // The set belongs to this call: dropping the call ends the probes.
    let mut set = JoinSet::new();
    for id in ids {
        let inner = inner.clone();
        set.spawn(async move { inner.refresh_models(&id).await });
    }
    while set.join_next().await.is_some() {}
}

/// Runs `<program> update` with a clean account environment and no input. A non-zero exit,
/// a program that cannot start and a timeout are all `UpdateFailed` with the last useful
/// line of what it said.
async fn run_updater(program: &Path, timeout: Duration) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.arg("update")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    clean_env(&mut cmd);
    cmd.env("PATH", child_path().await);
    let mut tree = ProcessTree::spawn(&mut cmd)
        .map_err(|e| Error::UpdateFailed(format!("could not start the program: {e}")))?;
    let (Some(stdout), Some(stderr)) = (tree.child.stdout.take(), tree.child.stderr.take()) else {
        return Err(Error::UpdateFailed("no output pipes".into()));
    };
    // `wait` also kills what the updater left in its group, which is what closes the pipes.
    let finished = tokio::time::timeout(timeout, async {
        let (out, err, status) = tokio::join!(
            read_tail(stdout, TAIL_BYTES),
            read_tail(stderr, TAIL_BYTES),
            tree.wait()
        );
        (out, err, status)
    })
    .await;
    let (out, err, status) = match finished {
        Ok(done) => done,
        Err(_) => {
            // Dropping the tree would kill it too; this waits for the exit as well.
            tree.kill_tree(KILL_GRACE).await.ok();
            return Err(Error::UpdateFailed(format!(
                "the program did not finish in {} minutes",
                (timeout.as_secs() / 60).max(1)
            )));
        }
    };
    let status = status.map_err(|e| Error::UpdateFailed(e.to_string()))?;
    if status.success() {
        return Ok(());
    }
    let line = last_line(&err)
        .or_else(|| last_line(&out))
        .unwrap_or_else(|| match status.code() {
            Some(code) => format!("the program exited with code {code}"),
            None => "the program was stopped".into(),
        });
    Err(Error::UpdateFailed(line))
}

/// The last `max` bytes of a stream. It reads to the end, so the program never blocks on a
/// full pipe, and memory stays bounded however much it prints.
async fn read_tail(mut pipe: impl AsyncRead + Unpin, max: usize) -> Vec<u8> {
    let mut tail: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 8 * 1024];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return tail,
            Ok(n) => {
                tail.extend(chunk.iter().take(n));
                if tail.len() > 2 * max {
                    tail.drain(..tail.len() - max);
                }
            }
        }
    }
}

/// The last line with something in it, safe to show: no color codes or control
/// characters, no `user:password@` in a link, bounded.
fn last_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .rev()
        .map(|line| {
            let plain: String = strip_ansi(line)
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            crate::git::scrub(&plain)
        })
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(LINE_CHARS).collect())
}

/// Removes `ESC [ ... letter` sequences, which is what a program that thinks it is on a
/// terminal prints for colors.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() || c == '~' {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_line_skips_blanks_and_cleans_colors_and_links() {
        let text = b"checking\n\x1b[31merror:\x1b[0m cannot reach https://user:hunter2@example.com/x\n\n  \n";
        assert_eq!(
            last_line(text).as_deref(),
            Some("error: cannot reach https://example.com/x")
        );
        assert_eq!(last_line(b"\n \x1b[0m\n"), None);
        let long = "y".repeat(1000);
        assert_eq!(
            last_line(long.as_bytes()).map(|l| l.chars().count()),
            Some(LINE_CHARS)
        );
    }

    #[tokio::test]
    async fn the_tail_of_a_long_stream_is_what_stays() {
        let data: Vec<u8> = (0..100_000u32)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let tail = read_tail(&data[..], 1000).await;
        assert!(tail.len() <= 2000 && tail.len() >= 1000);
        assert!(data.ends_with(&tail));
    }
}
