//! Accounts: their folders, API keys, login state and the environment of an agent run.
//!
//! Logins are done and checked by the official programs only. Nothing here reads, copies
//! or logs a credential file, and a key lives in the OS keychain and in memory, never on disk.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdout, Command};

use crate::error::{Error, Result};
use crate::model::{Account, AccountId, AccountKind, AccountState, Provider};
use crate::platform::{self, ProcessTree};
use crate::store::Store;

#[cfg(test)]
mod tests;

pub(crate) const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);
const KILL_GRACE: Duration = Duration::from_secs(2);
const KEYCHAIN_SERVICE: &str = "apex";
const MAX_SLOTS: u8 = 8;

/// How a login ended, when the program could be started and watched.
#[derive(Debug, Clone, PartialEq)]
pub enum LoginOutcome {
    /// The program ended; this is the state it left the account in.
    Finished(AccountState),
    /// Nobody finished it in time.
    TimedOut,
    /// The user cancelled. Not a failure.
    Cancelled,
}

// ------------------------------------------------------------------- secrets

/// A secret that cannot be printed or serialized by accident.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// For the one place that hands it to a child process or the keychain.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// What an agent run needs from its account. `vars` holds folders only. The key is
/// apart so `Debug` stays safe; the adapter sets `api_key_var(provider)` from it.
#[derive(Debug, Clone, Default)]
pub struct AgentEnv {
    pub vars: Vec<(String, String)>,
    pub api_key: Option<Secret>,
}

impl AgentEnv {
    /// Replaces the key wherever it appears, so nothing derived from provider output can leak it.
    pub(crate) fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match &self.api_key {
            Some(key) if !key.expose().is_empty() && text.contains(key.expose()) => {
                Cow::Owned(text.replace(key.expose(), "***"))
            }
            _ => Cow::Borrowed(text),
        }
    }
}

/// The variable the official program reads an API key from.
pub fn api_key_var(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "ANTHROPIC_API_KEY",
        Provider::Codex => "OPENAI_API_KEY",
    }
}

fn config_var(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
    }
}

// ------------------------------------------------------------------ keychain

/// Blocking: call from `spawn_blocking`.
pub trait Keychain: Send + Sync {
    fn set(&self, id: &AccountId, key: &Secret) -> Result<()>;
    fn get(&self, id: &AccountId) -> Result<Option<Secret>>;
    /// Deleting a key that is not there is fine.
    fn delete(&self, id: &AccountId) -> Result<()>;
}

/// Keys in memory only. For tests, and the fallback of `SystemKeychain`.
#[derive(Default)]
pub struct MemoryKeychain(Mutex<HashMap<AccountId, Secret>>);

impl MemoryKeychain {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<AccountId, Secret>> {
        // A panic while holding the map cannot leave it half-written.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Keychain for MemoryKeychain {
    fn set(&self, id: &AccountId, key: &Secret) -> Result<()> {
        self.map().insert(id.clone(), key.clone());
        Ok(())
    }
    fn get(&self, id: &AccountId) -> Result<Option<Secret>> {
        Ok(self.map().get(id).cloned())
    }
    fn delete(&self, id: &AccountId) -> Result<()> {
        self.map().remove(id);
        Ok(())
    }
}

/// The OS keychain (Secret Service, Keychain, Credential Manager). Without one (no
/// Secret Service on this Linux session) a key lives in memory until the app exits, the
/// account then shows `KeyMissing`, and the user types it again. Never written to disk.
#[derive(Default)]
pub struct SystemKeychain {
    fallback: MemoryKeychain,
}

fn unavailable(e: &keyring::Error) -> bool {
    matches!(
        e,
        keyring::Error::PlatformFailure(_)
            | keyring::Error::NoStorageAccess(_)
            | keyring::Error::NoDefaultStore
    )
}

fn keychain_err(e: &keyring::Error) -> Error {
    Error::Keychain(e.to_string())
}

impl Keychain for SystemKeychain {
    fn set(&self, id: &AccountId, key: &Secret) -> Result<()> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, &id.0);
        match entry.and_then(|e| e.set_password(key.expose())) {
            Ok(()) => self.fallback.delete(id),
            Err(e) if unavailable(&e) => {
                tracing::warn!(error = %e, "no keychain: the API key stays in memory until the app exits");
                self.fallback.set(id, key)
            }
            Err(e) => Err(keychain_err(&e)),
        }
    }

    fn get(&self, id: &AccountId) -> Result<Option<Secret>> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, &id.0);
        match entry.and_then(|e| e.get_password()) {
            Ok(key) => Ok(Some(Secret(key))),
            Err(e) if unavailable(&e) || matches!(e, keyring::Error::NoEntry) => {
                self.fallback.get(id)
            }
            Err(e) => Err(keychain_err(&e)),
        }
    }

    fn delete(&self, id: &AccountId) -> Result<()> {
        self.fallback.delete(id)?;
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, &id.0);
        match entry.and_then(|e| e.delete_credential()) {
            Ok(()) => Ok(()),
            Err(e) if unavailable(&e) || matches!(e, keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_err(&e)),
        }
    }
}

// ------------------------------------------------------------------- folders

/// An account as stored: the public face plus where its program keeps its login.
#[derive(Debug, Clone)]
pub struct StoredAccount {
    pub account: Account,
    pub config_dir: PathBuf,
}

fn accounts_root(data_dir: &Path) -> PathBuf {
    data_dir.join("accounts")
}

/// `~/.claude` or `~/.codex`: where the program looks when its variable is not set.
fn native_dir(provider: Provider, home: Option<&Path>) -> Result<PathBuf> {
    let name = match provider {
        Provider::Claude => ".claude",
        Provider::Codex => ".codex",
    };
    home.map(|h| h.join(name))
        .ok_or(Error::NotFound("home directory"))
}

/// The user's own folder: what their variable says, else the native one.
fn default_dir(provider: Provider, var: Option<OsString>, home: Option<&Path>) -> Result<PathBuf> {
    match var.filter(|v| !v.is_empty()) {
        Some(dir) => Ok(dir.into()),
        None => native_dir(provider, home),
    }
}

/// Deletes `dir` only when it is inside `data_dir/accounts` once symlinks are resolved,
/// so a default folder, a repository or a link out of the managed area is never touched.
/// Returns whether it deleted anything.
pub(crate) fn remove_managed_dir(data_dir: &Path, dir: &Path) -> Result<bool> {
    let (Ok(root), Ok(target)) = (
        std::fs::canonicalize(accounts_root(data_dir)),
        std::fs::canonicalize(dir),
    ) else {
        return Ok(false); // nothing there
    };
    if target == root || !target.starts_with(&root) {
        return Ok(false);
    }
    std::fs::remove_dir_all(target)?;
    Ok(true)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?
}

// ------------------------------------------------------------------ accounts

#[derive(Clone)]
pub struct Accounts {
    store: Store,
    keychain: Arc<dyn Keychain>,
    home: Option<PathBuf>,
    /// Read `CLAUDE_CONFIG_DIR` / `CODEX_HOME` to find the user's own folder.
    use_env: bool,
    /// One read-modify-write of an account record at a time, so a rename, a login, a model
    /// list and a limit that overlap cannot undo each other.
    updates: Arc<tokio::sync::Mutex<()>>,
    login_timeout: Duration,
}

impl Accounts {
    pub fn new(store: Store, keychain: Arc<dyn Keychain>) -> Self {
        Self {
            store,
            keychain,
            home: std::env::home_dir(),
            use_env: true,
            updates: Arc::default(),
            login_timeout: LOGIN_TIMEOUT,
        }
    }

    /// Replaces the home folder, for tests. The user's own account variables are then
    /// ignored too, so nothing of the real machine leaks in.
    #[must_use]
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self.use_env = false;
        self
    }

    /// How long a login may wait for the user. For tests.
    #[must_use]
    pub fn with_login_timeout(mut self, timeout: Duration) -> Self {
        self.login_timeout = timeout;
        self
    }

    fn env_dir(&self, provider: Provider) -> Option<OsString> {
        self.use_env
            .then(|| std::env::var_os(config_var(provider)))
            .flatten()
    }

    pub async fn list(&self) -> Result<Vec<Account>> {
        Ok(self
            .store
            .accounts()
            .await?
            .into_iter()
            .map(|a| a.account)
            .collect())
    }

    async fn stored(&self, id: &AccountId) -> Result<StoredAccount> {
        self.store
            .account(id)
            .await?
            .ok_or(Error::NotFound("account"))
    }

    async fn save(
        &self,
        provider: Provider,
        kind: AccountKind,
        name: &str,
        slots: u8,
        dir: PathBuf,
        state: AccountState,
    ) -> Result<Account> {
        if !(1..=MAX_SLOTS).contains(&slots) {
            return Err(Error::Invalid(format!("slots must be 1 to {MAX_SLOTS}")));
        }
        let account = Account {
            id: AccountId::generate(),
            provider,
            kind,
            name: name.to_owned(),
            slots,
            in_use: 0,
            state,
            models: Vec::new(),
            email: None,
            plan: None,
            color: None,
        };
        self.store
            .upsert_account(&StoredAccount {
                account: account.clone(),
                config_dir: dir,
            })
            .await?;
        Ok(account)
    }

    /// A subscription account with a folder of its own, not logged in yet: call `login`.
    pub async fn add_subscription(
        &self,
        provider: Provider,
        name: &str,
        slots: u8,
    ) -> Result<Account> {
        let dir = self.new_managed_dir().await?;
        self.save(
            provider,
            AccountKind::Subscription,
            name,
            slots,
            dir,
            AccountState::Disconnected,
        )
        .await
    }

    /// An API-key account. The key goes to the keychain and is never stored elsewhere.
    pub async fn add_api_key(
        &self,
        provider: Provider,
        name: &str,
        slots: u8,
        key: Secret,
    ) -> Result<Account> {
        let dir = self.new_managed_dir().await?;
        let account = self
            .save(
                provider,
                AccountKind::ApiKey,
                name,
                slots,
                dir,
                AccountState::Ready,
            )
            .await?;
        self.set_key(&account.id, key).await?;
        Ok(account)
    }

    /// Types the key again after `KeyMissing`.
    pub async fn set_api_key(&self, id: &AccountId, key: Secret) -> Result<Account> {
        if self.stored(id).await?.account.kind != AccountKind::ApiKey {
            return Err(Error::Invalid("not an API key account".into()));
        }
        self.set_key(id, key).await?;
        self.update(id, |a| a.state = AccountState::Ready).await
    }

    async fn set_key(&self, id: &AccountId, key: Secret) -> Result<()> {
        let (keychain, id) = (self.keychain.clone(), id.clone());
        blocking(move || keychain.set(&id, &key)).await
    }

    async fn new_managed_dir(&self) -> Result<PathBuf> {
        let dir = accounts_root(self.store.data_dir()).join(AccountId::generate().0);
        tokio::fs::create_dir_all(&dir).await?;
        Ok(dir)
    }

    /// The account the user already has: their `CLAUDE_CONFIG_DIR` / `CODEX_HOME`, or
    /// `~/.claude` / `~/.codex`. It keeps that folder and Apex never deletes it.
    pub async fn add_default(&self, provider: Provider, name: &str, slots: u8) -> Result<Account> {
        let dir = default_dir(provider, self.env_dir(provider), self.home.as_deref())?;
        self.save(
            provider,
            AccountKind::Subscription,
            name,
            slots,
            dir,
            AccountState::Disconnected,
        )
        .await
    }

    /// First-run helper: adds the user's own account only when its program is logged in
    /// and the folder is not an account already. Returns it, ready.
    pub async fn adopt_default(
        &self,
        provider: Provider,
        name: &str,
        program: &Path,
    ) -> Result<Option<Account>> {
        let dir = default_dir(provider, self.env_dir(provider), self.home.as_deref())?;
        if self
            .store
            .accounts()
            .await?
            .iter()
            .any(|a| a.config_dir == dir && a.account.provider == provider)
        {
            return Ok(None);
        }
        if !logged_in(provider, program, &self.vars(provider, &dir))
            .await
            .unwrap_or(false)
        {
            return Ok(None);
        }
        let account = self
            .save(
                provider,
                AccountKind::Subscription,
                name,
                1,
                dir,
                AccountState::Ready,
            )
            .await?;
        Ok(Some(account))
    }

    /// Changes the public record (state, models, name, slots) and saves it.
    pub async fn update(
        &self,
        id: &AccountId,
        change: impl FnOnce(&mut Account),
    ) -> Result<Account> {
        // An async lock, held across the store calls on purpose: it guards nothing else.
        let _one_at_a_time = self.updates.lock().await;
        let mut stored = self.stored(id).await?;
        change(&mut stored.account);
        stored.account.id = id.clone();
        self.store.upsert_account(&stored).await?;
        Ok(stored.account)
    }

    /// The folder variable for a run. Not set for a default folder the program already
    /// finds by itself: Claude Code keeps `~/.claude.json` elsewhere once it is set.
    fn vars(&self, provider: Provider, dir: &Path) -> Vec<(String, String)> {
        let native = native_dir(provider, self.home.as_deref()).ok();
        if native.as_deref() == Some(dir) {
            return Vec::new();
        }
        vec![(
            config_var(provider).to_owned(),
            dir.to_string_lossy().into_owned(),
        )]
    }

    /// What the agent of this account runs with. An API-key account whose key is gone
    /// becomes `KeyMissing` and returns an error.
    pub async fn env(&self, id: &AccountId) -> Result<AgentEnv> {
        let stored = self.stored(id).await?;
        let provider = stored.account.provider;
        let vars = self.vars(provider, &stored.config_dir);
        if stored.account.kind == AccountKind::Subscription {
            return Ok(AgentEnv {
                vars,
                api_key: None,
            });
        }
        match self.key(id).await? {
            Some(key) => Ok(AgentEnv {
                vars,
                api_key: Some(key),
            }),
            None => {
                self.update(id, |a| a.state = AccountState::KeyMissing)
                    .await?;
                Err(Error::Keychain("the API key is not in the keychain".into()))
            }
        }
    }

    async fn key(&self, id: &AccountId) -> Result<Option<Secret>> {
        let (keychain, id) = (self.keychain.clone(), id.clone());
        blocking(move || keychain.get(&id)).await
    }

    /// Asks the official program (or the keychain, for a key) and saves the state:
    /// `Ready`, `Disconnected` or `KeyMissing`. A `Limited` account that is still logged
    /// in stays `Limited`; only the engine knows when the limit ends.
    pub async fn check(&self, id: &AccountId, program: &Path) -> Result<AccountState> {
        let stored = self.stored(id).await?;
        let state = match stored.account.kind {
            AccountKind::ApiKey if self.key(id).await?.is_some() => AccountState::Ready,
            AccountKind::ApiKey => AccountState::KeyMissing,
            AccountKind::Subscription => {
                let vars = self.vars(stored.account.provider, &stored.config_dir);
                match (
                    logged_in(stored.account.provider, program, &vars).await?,
                    &stored.account.state,
                ) {
                    (true, limited @ AccountState::Limited { .. }) => limited.clone(),
                    (true, _) => AccountState::Ready,
                    (false, _) => AccountState::Disconnected,
                }
            }
        };
        self.update(id, |a| a.state = state.clone()).await?;
        Ok(state)
    }

    /// Runs the official login with the account's folder. The program opens the browser
    /// itself; when it prints a link (and may wait for a pasted code) the first `https`
    /// one goes to `on_url`. Ends when the program exits, `cancel` completes or 10 minutes
    /// pass, killing the program and everything it started. Then checks the state.
    pub async fn login(
        &self,
        id: &AccountId,
        program: &Path,
        on_url: impl FnMut(&str) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<LoginOutcome> {
        self.login_within(id, program, on_url, cancel, self.login_timeout)
            .await
    }

    async fn login_within(
        &self,
        id: &AccountId,
        program: &Path,
        mut on_url: impl FnMut(&str) + Send,
        cancel: impl Future<Output = ()> + Send,
        timeout: Duration,
    ) -> Result<LoginOutcome> {
        let stored = self.stored(id).await?;
        let provider = stored.account.provider;
        if stored.account.kind != AccountKind::Subscription {
            return Err(Error::Invalid("only subscription accounts log in".into()));
        }
        let args: &[&str] = match provider {
            Provider::Claude => &["auth", "login"],
            Provider::Codex => &["login"],
        };
        let vars = self.vars(provider, &stored.config_dir);
        let mut cmd = command(program, args, &vars, Stdio::piped()).await;
        let mut tree = ProcessTree::spawn(&mut cmd)?;
        let (Some(out), Some(err)) = (tree.child.stdout.take(), tree.child.stderr.take()) else {
            return Err(Error::Invalid("login program has no output".into()));
        };
        let ended = {
            let run = drive_login(&mut tree, out, err, &mut on_url);
            tokio::select! {
                r = tokio::time::timeout(timeout, run) => match r {
                    Ok(done) => done.map(|()| None),
                    Err(_) => Ok(Some(LoginOutcome::TimedOut)),
                },
                () = cancel => Ok(Some(LoginOutcome::Cancelled)),
            }
        };
        if let Some(why) = ended? {
            tree.kill_tree(KILL_GRACE).await?;
            return Ok(why);
        }
        self.check(id, program).await.map(LoginOutcome::Finished)
    }

    /// Deletes the key and the account's folder when Apex made it, then the record.
    pub async fn remove(&self, id: &AccountId) -> Result<()> {
        let stored = self.stored(id).await?;
        let (keychain, key_id) = (self.keychain.clone(), id.clone());
        blocking(move || keychain.delete(&key_id)).await?;
        let data_dir = self.store.data_dir().to_owned();
        blocking(move || remove_managed_dir(&data_dir, &stored.config_dir).map(drop)).await?;
        self.store.delete_account(id).await
    }

    /// `Store::delete_all_data` plus the keys of every account it removed.
    pub async fn delete_all_data(&self) -> Result<()> {
        let ids = self.store.delete_all_data().await?;
        let keychain = self.keychain.clone();
        blocking(move || ids.iter().try_for_each(|id| keychain.delete(id))).await
    }
}

// ------------------------------------------------------ official programs

/// The child gets only what the chosen account allows: no account variable of ours.
async fn command(
    program: &Path,
    args: &[&str],
    vars: &[(String, String)],
    stderr: Stdio,
) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr);
    platform::clean_env(&mut cmd);
    cmd.env("PATH", platform::child_path().await);
    cmd.envs(vars.iter().map(|(k, v)| (k, v)));
    cmd
}

/// `claude auth status` prints JSON with `loggedIn`; `codex login status` answers with
/// its exit code. Output is parsed, never logged: it can hold an email.
async fn logged_in(provider: Provider, program: &Path, vars: &[(String, String)]) -> Result<bool> {
    let args: &[&str] = match provider {
        Provider::Claude => &["auth", "status"],
        Provider::Codex => &["login", "status"],
    };
    let mut cmd = command(program, args, vars, Stdio::null()).await;
    let mut tree = ProcessTree::spawn(&mut cmd)?;
    let mut stdout = tree
        .child
        .stdout
        .take()
        .ok_or_else(|| Error::Invalid("no stdout".into()))?;
    let run = async {
        let mut out = String::new();
        (&mut stdout)
            .take(64 * 1024)
            .read_to_string(&mut out)
            .await?;
        Ok::<_, Error>((tree.wait().await?, out))
    };
    // On timeout the future and `tree` drop, which kills the process group.
    let (status, out) = tokio::time::timeout(STATUS_TIMEOUT, run)
        .await
        .map_err(|_| Error::Agent("login status timed out".into()))??;
    match provider {
        Provider::Codex => Ok(status.success()),
        Provider::Claude => serde_json::from_str::<serde_json::Value>(out.trim())
            .ok()
            .and_then(|v| v.get("loggedIn")?.as_bool())
            .ok_or_else(|| Error::Agent("unexpected output of `claude auth status`".into())),
    }
}

/// Reads both pipes until the program exits, reporting the first link. A pipe held open
/// by something the program started does not keep this waiting.
async fn drive_login(
    tree: &mut ProcessTree,
    out: ChildStdout,
    err: ChildStderr,
    on_url: &mut (impl FnMut(&str) + Send),
) -> Result<()> {
    let (mut out, mut err) = (BufReader::new(out).lines(), BufReader::new(err).lines());
    let (mut out_open, mut err_open, mut reported) = (true, true, false);
    loop {
        let line = tokio::select! {
            biased;
            l = out.next_line(), if out_open => l.ok().flatten().or_else(|| { out_open = false; None }),
            l = err.next_line(), if err_open => l.ok().flatten().or_else(|| { err_open = false; None }),
            status = tree.child.wait() => {
                status?;
                break;
            }
        };
        if !reported && let Some(url) = line.as_deref().and_then(first_https_url) {
            on_url(url);
            reported = true;
        }
    }
    tree.wait().await?; // also kills what the program left running
    Ok(())
}

/// The first `https://` link in a line, up to whitespace, a control character (an ANSI
/// escape ends it) or a quote.
fn first_https_url(line: &str) -> Option<&str> {
    let start = line.find("https://")?;
    let rest = line.get(start..)?;
    let end = rest
        .find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>'))
        .unwrap_or(rest.len());
    rest.get(..end).filter(|u| u.len() > "https://".len())
}
