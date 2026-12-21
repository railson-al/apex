//! Helpers to run the adapters against the fake agent binary.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::timeout;

use super::{Access, AgentEnv, AgentEvent, Secret, Session, SessionConfig, TurnEnd, spawn};
use crate::model::Provider;

const WAIT: Duration = Duration::from_secs(30);

/// Path of the fake agent, built on first use (a nested `cargo build`, a no-op when current).
pub fn fake_agent() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let status = std::process::Command::new(env!("CARGO"))
            .args(["build", "-q", "-p", "apex-fake-agent"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .unwrap();
        assert!(status.success(), "building the fake agent failed");
        // target/debug/deps/<test binary> -> target/debug/fake-agent
        let exe = std::env::current_exe().unwrap();
        exe.parent()
            .and_then(Path::parent)
            .unwrap()
            .join(if cfg!(windows) {
                "fake-agent.exe"
            } else {
                "fake-agent"
            })
    })
}

pub fn config(provider: Provider, dir: &Path, access: Access) -> SessionConfig {
    let var = match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
    };
    let account = dir.join("account");
    std::fs::create_dir_all(&account).unwrap();
    SessionConfig {
        program: fake_agent().to_owned(),
        cwd: dir.to_owned(),
        env: AgentEnv {
            vars: vec![(var.into(), account.display().to_string())],
            api_key: None,
        },
        model: "fake-model".into(),
        effort: None,
        access,
        resume: None,
        append_system_prompt: None,
        raw_sink: None,
    }
}

pub fn with_key(mut c: SessionConfig, key: &str) -> SessionConfig {
    c.env.api_key = Some(Secret::new(key));
    c
}

pub struct Run {
    pub session: Session,
    pub rx: mpsc::Receiver<AgentEvent>,
}

impl Run {
    pub async fn start(provider: Provider, config: SessionConfig) -> Self {
        let (session, rx) = spawn(provider, config).await.unwrap();
        Self { session, rx }
    }

    pub async fn next(&mut self) -> Option<AgentEvent> {
        let e = timeout(WAIT, self.rx.recv())
            .await
            .expect("no event in time");
        if std::env::var_os("APEX_DEBUG_EVENTS").is_some() {
            eprintln!("event {e:?}");
        }
        e
    }

    /// Events up to and including the first one `found` accepts.
    pub async fn until(&mut self, found: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
        let mut seen = Vec::new();
        while let Some(e) = self.next().await {
            let hit = found(&e);
            seen.push(e);
            if hit {
                return seen;
            }
        }
        panic!("stream ended before the awaited event: {seen:?}");
    }

    pub async fn until_turn_end(&mut self) -> Vec<AgentEvent> {
        self.until(|e| matches!(e, AgentEvent::TurnEnded(_))).await
    }

    /// Sends and collects the whole turn.
    pub async fn turn(&mut self, text: &str) -> Vec<AgentEvent> {
        self.session.send(text).await.unwrap();
        self.until_turn_end().await
    }

    /// Shuts the session down and returns what was still queued.
    pub async fn shutdown(self) -> Vec<AgentEvent> {
        let Self { session, mut rx } = self;
        session.shutdown().await;
        let mut seen = Vec::new();
        while let Some(e) = timeout(WAIT, rx.recv())
            .await
            .expect("stream did not close")
        {
            seen.push(e);
        }
        seen
    }

    pub async fn rest(&mut self) -> Vec<AgentEvent> {
        let mut seen = Vec::new();
        while let Some(e) = self.next().await {
            seen.push(e);
        }
        seen
    }
}

pub fn text_of(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

pub fn ended(events: &[AgentEvent]) -> Vec<&TurnEnd> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::TurnEnded(t) => Some(t),
            _ => None,
        })
        .collect()
}
