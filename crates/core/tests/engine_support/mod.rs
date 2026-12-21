#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Helpers for the engine tests: the fake agent standing in for `claude` and `codex`, a
//! fake `gh`, real git repositories in temp directories and an in-memory keychain.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use apex_core::accounts::MemoryKeychain;
use apex_core::engine::{Engine, EngineConfig, EngineOptions};
use apex_core::model::*;
use tempfile::TempDir;
use tokio::sync::broadcast;

#[path = "../common/mod.rs"]
pub mod common;

pub const WAIT: Duration = Duration::from_secs(40);

/// The fake agent, built on first use (a nested `cargo build`, a no-op when current).
pub fn fake_agent() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let status = std::process::Command::new(env!("CARGO"))
            .args(["build", "-q", "-p", "apex-fake-agent"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .unwrap();
        assert!(status.success(), "building the fake agent failed");
        let exe = std::env::current_exe().unwrap();
        exe.parent()
            .and_then(Path::parent)
            .unwrap()
            .join("fake-agent")
    })
}

/// `claude`, `codex` (both the fake agent) and `gh` (a script), in one folder.
pub struct Bins {
    pub dir: TempDir,
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub gh: PathBuf,
    pub gh_state: PathBuf,
}

const GH: &str = r#"#!/bin/sh
STATE="$(dirname "$0")/gh-state"
mkdir -p "$STATE"
if [ -f "$STATE/logged-out" ]; then echo "To get started with GitHub CLI, please run:  gh auth login" >&2; exit 1; fi
echo "$@" >> "$STATE/calls"
state() { cat "$STATE/pr-state" 2>/dev/null || echo OPEN; }
view() {
  case "$*" in
    *headRefOid*) printf '{"headRefOid":"%s"}\n' "$(git rev-parse HEAD)" ;;
    *) printf '{"number":7,"url":"https://github.test/o/r/pull/7","title":"%s","baseRefName":"main","state":"%s","isDraft":%s,"createdAt":"2024-05-06T07:08:09Z","statusCheckRollup":[],"files":[]}\n' "$(cat "$STATE/title" 2>/dev/null)" "$(state)" "$(cat "$STATE/draft" 2>/dev/null || echo false)" ;;
  esac
}
case "$1 $2" in
  "pr list") if [ -f "$STATE/created" ]; then echo '[{"number":7}]'; else echo '[]'; fi ;;
  "pr create")
    touch "$STATE/created"; echo false > "$STATE/draft"
    prev=""
    for a in "$@"; do
      [ "$prev" = "--title" ] && printf '%s' "$a" > "$STATE/title"
      [ "$a" = "--draft" ] && echo true > "$STATE/draft"
      prev="$a"
    done
    cat > "$STATE/body"
    echo "https://github.test/o/r/pull/7" ;;
  "pr view") view "$@" ;;
  "pr merge") echo MERGED > "$STATE/pr-state" ;;
  "repo view") echo '{"squashMergeAllowed":true,"mergeCommitAllowed":true,"rebaseMergeAllowed":true,"viewerDefaultMergeMethod":"SQUASH"}' ;;
  *) echo "fake gh: unknown $*" >&2; exit 2 ;;
esac
"#;

impl Bins {
    pub fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let link = |name: &str| {
            let path = dir.path().join(name);
            std::os::unix::fs::symlink(fake_agent(), &path).unwrap();
            path
        };
        let gh = dir.path().join("gh");
        std::fs::write(&gh, GH).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self {
            claude: link("claude"),
            codex: link("codex"),
            gh_state: dir.path().join("gh-state"),
            gh,
            dir,
        }
    }

    pub fn gh_calls(&self) -> String {
        std::fs::read_to_string(self.gh_state.join("calls")).unwrap_or_default()
    }

    pub fn gh_body(&self) -> String {
        std::fs::read_to_string(self.gh_state.join("body")).unwrap_or_default()
    }

    pub fn gh_set(&self, file: &str, value: &str) {
        std::fs::create_dir_all(&self.gh_state).unwrap();
        std::fs::write(self.gh_state.join(file), value).unwrap();
    }
}

pub fn settings_with(bins: &Bins) -> Settings {
    let mut program_paths = BTreeMap::new();
    program_paths.insert("claude".to_owned(), bins.claude.clone());
    program_paths.insert("codex".to_owned(), bins.codex.clone());
    program_paths.insert("gh".to_owned(), bins.gh.clone());
    Settings {
        program_paths,
        ..Settings::default()
    }
}

pub fn options(home: &Path) -> EngineOptions {
    EngineOptions {
        home: Some(home.to_owned()),
        background_setup: false,
        ..EngineOptions::default()
    }
}

pub struct Harness {
    pub engine: Engine,
    pub data: TempDir,
    pub home: TempDir,
    pub bins: Bins,
    pub keychain: Arc<MemoryKeychain>,
    pub rx: broadcast::Receiver<Event>,
}

impl Harness {
    pub async fn new() -> Self {
        Self::with(|_| {}).await
    }

    pub async fn with(tweak: impl FnOnce(&mut EngineOptions)) -> Self {
        let data = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        let bins = Bins::new();
        let keychain = Arc::new(MemoryKeychain::default());
        let mut opts = options(home.path());
        tweak(&mut opts);
        let engine = Engine::open_with(
            EngineConfig {
                data_dir: data.path().to_owned(),
                keychain: keychain.clone(),
            },
            opts,
        )
        .await
        .unwrap();
        engine.update_settings(settings_with(&bins)).await.unwrap();
        let rx = engine.subscribe();
        Self {
            engine,
            data,
            home,
            bins,
            keychain,
            rx,
        }
    }

    /// Reopens the same data folder in a new engine (after `shutdown`).
    pub async fn reopen(&mut self, tweak: impl FnOnce(&mut EngineOptions)) {
        let mut opts = options(self.home.path());
        tweak(&mut opts);
        self.engine = Engine::open_with(
            EngineConfig {
                data_dir: self.data.path().to_owned(),
                keychain: self.keychain.clone(),
            },
            opts,
        )
        .await
        .unwrap();
        self.rx = self.engine.subscribe();
    }

    /// Waits until `check` finds something in the snapshot. The events only say when to look.
    pub async fn until<T>(&mut self, mut check: impl FnMut(&Snapshot) -> Option<T>) -> T {
        let wait = async {
            loop {
                let snap = self.engine.snapshot().await.unwrap();
                if let Some(found) = check(&snap) {
                    return found;
                }
                match self.rx.recv().await {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => panic!("engine closed"),
                }
            }
        };
        match tokio::time::timeout(WAIT, wait).await {
            Ok(v) => v,
            Err(_) => {
                let snap = self.engine.snapshot().await.unwrap();
                panic!(
                    "timed out; threads: {:#?}",
                    snap.threads
                        .iter()
                        .map(|t| (&t.title, t.stage, t.status, &t.note))
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    pub async fn until_thread(&mut self, id: &ThreadId, check: impl Fn(&Thread) -> bool) -> Thread {
        let id = id.clone();
        self.until(move |s| s.threads.iter().find(|t| t.id == id && check(t)).cloned())
            .await
    }

    pub async fn until_items<T>(
        &mut self,
        id: &ThreadId,
        check: impl Fn(&[Item]) -> Option<T>,
    ) -> T {
        let wait = async {
            loop {
                let items = self
                    .engine
                    .thread_items(id.clone(), None, 1000)
                    .await
                    .unwrap();
                if let Some(found) = check(&items) {
                    return found;
                }
                match self.rx.recv().await {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => panic!("engine closed"),
                }
            }
        };
        match tokio::time::timeout(WAIT, wait).await {
            Ok(v) => v,
            Err(_) => {
                let items = self
                    .engine
                    .thread_items(id.clone(), None, 1000)
                    .await
                    .unwrap();
                panic!("timed out; items: {items:#?}");
            }
        }
    }

    /// Waits for the thread to be waiting for the user with `note`.
    pub async fn until_note(&mut self, id: &ThreadId, note: Note) -> Thread {
        self.until_thread(id, move |t| t.note == note).await
    }

    pub async fn thread(&self, id: &ThreadId) -> Thread {
        self.engine
            .snapshot()
            .await
            .unwrap()
            .threads
            .into_iter()
            .find(|t| &t.id == id)
            .unwrap()
    }

    pub async fn items(&self, id: &ThreadId) -> Vec<Item> {
        self.engine
            .thread_items(id.clone(), None, 1000)
            .await
            .unwrap()
    }

    /// A subscription account for the fake agent, once logged in and its models are known.
    pub async fn account(&mut self, provider: Provider, name: &str) -> Account {
        let account = self
            .engine
            .connect_account(provider, AccountKind::Subscription, name.into(), None)
            .await
            .unwrap();
        assert!(matches!(account.state, AccountState::Disconnected));
        let id = account.id.clone();
        self.until(|s| {
            s.accounts
                .iter()
                .find(|a| a.id == id && a.state == AccountState::Ready && !a.models.is_empty())
                .cloned()
        })
        .await
    }

    /// A trusted project on a fresh repository (a bare `origin` is added).
    pub async fn project(&mut self) -> (Project, TempDir, TempDir) {
        let repo = common::repo();
        let origin = common::add_remote(repo.path());
        common::git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
        let project = self.project_at(repo.path()).await;
        (project, repo, origin)
    }

    /// A trusted project on the repository in `dir`, whatever state it is in.
    pub async fn project_at(&mut self, dir: &Path) -> Project {
        let project = self.engine.add_project(dir.to_owned()).await.unwrap();
        self.engine.trust_project(project.id.clone()).await.unwrap();
        self.engine
            .snapshot()
            .await
            .unwrap()
            .projects
            .into_iter()
            .find(|p| p.id == project.id)
            .unwrap()
    }

    pub async fn new_thread(
        &mut self,
        project: &Project,
        account: &Account,
        model: &str,
        text: &str,
    ) -> Thread {
        self.engine
            .create_thread(NewThread {
                project_id: project.id.clone(),
                selection: selection(account, model),
                permission: Permission::Ask,
                text: text.into(),
                workspace: Workspace::Current { branch: None },
            })
            .await
            .unwrap()
    }

    pub async fn account_of(&self, id: &AccountId) -> Account {
        self.engine
            .snapshot()
            .await
            .unwrap()
            .accounts
            .into_iter()
            .find(|a| &a.id == id)
            .unwrap()
    }
}

pub fn selection(account: &Account, model: &str) -> Selection {
    Selection {
        account_id: account.id.clone(),
        model: model.into(),
        effort: None,
    }
}

pub fn agent_texts(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::Agent { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

pub fn has_agent_text(items: &[Item], needle: &str) -> bool {
    agent_texts(items).iter().any(|t| t.contains(needle))
}

/// Process ids in a `child pid N` message.
pub fn child_pid(items: &[Item]) -> Option<u32> {
    agent_texts(items)
        .iter()
        .find_map(|t| t.strip_prefix("child pid ")?.trim().parse().ok())
}

/// A FIFO whose writers are the grandchildren of the fake agent: reading it to the end
/// returns once they are all dead, which is how a test waits for a process tree to be killed.
pub struct Fifo {
    pub path: PathBuf,
    _dir: TempDir,
}

impl Fifo {
    pub fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        Self { path, _dir: dir }
    }

    /// Starts reading: the fake agent's `spawn-child` blocks until someone does. Await
    /// the result with `closed`.
    pub fn reader(&self) -> tokio::task::JoinHandle<()> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let mut file = std::fs::File::open(path).unwrap();
            let mut sink = Vec::new();
            file.read_to_end(&mut sink).unwrap();
        })
    }
}

/// Returns once every process that held the FIFO's write end is dead.
pub async fn closed(reader: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(WAIT, reader)
        .await
        .expect("the process tree was not killed")
        .unwrap();
}

/// A task description that scripts the fake agent per stage.
pub struct Script {
    parts: Vec<String>,
}

impl Script {
    pub fn new() -> Self {
        Self { parts: Vec::new() }
    }

    /// `[[only:Stage: name]]` followed by raw directives.
    pub fn stage(mut self, stage: &str, directives: &str) -> Self {
        self.parts
            .push(format!("[[only:Stage: {stage}]]{directives}"));
        self
    }

    /// Like `stage`, for one round of the Review/Implementation loop.
    pub fn round(mut self, stage: &str, round: u32, directives: &str) -> Self {
        self.parts.push(format!(
            "[[only:Stage: {stage}\nRound: {round}]]{directives}"
        ));
        self
    }

    pub fn build(self) -> String {
        format!("{}[[only:]]", self.parts.join("\n"))
    }
}

pub fn json_block(json: &str) -> String {
    format!("[[say:Done.\n```json\n{json}\n```]]")
}

pub const PLAN: &str = r#"{"steps":["write the file"],"files":["out.txt"],"tests":["none"]}"#;
pub const IMPL: &str =
    r#"{"summary":"wrote out.txt","commitMessage":"feat: add out.txt","tests":["ran nothing"]}"#;
pub const APPROVED: &str = r#"{"approved":true,"problems":[],"summary":"looks good"}"#;
pub const REJECTED: &str = r#"{"approved":false,"problems":["add a newline"],"summary":"not yet"}"#;

/// Searching, Planning, Implementation (writes `out.txt`) and an approving Review.
pub fn happy_script() -> Script {
    Script::new()
        .stage("searching", "[[say:Found the place.]]")
        .stage("planning", &json_block(PLAN))
        .stage(
            "implementation",
            &format!("[[write:out.txt:hello\n]]{}", json_block(IMPL)),
        )
        .stage("review", &json_block(APPROVED))
}
