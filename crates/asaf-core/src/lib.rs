//! Domínio e persistência (SQLite): projetos, threads, mensagens, uso, configurações.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use asaf_protocol::{
    AgentKind, Message, Project, ProjectMeta, Role, Settings, Thread, ThreadState, UsageTotals,
};
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("banco de dados: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("não encontrado: {0}")]
    NotFound(String),
    #[error("inválido: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS threads (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  worktree_path TEXT NOT NULL, agent TEXT NOT NULL, title TEXT NOT NULL,
  agent_session_id TEXT, state TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY,
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  role TEXT NOT NULL, content TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id, created_at);
CREATE TABLE IF NOT EXISTS usage (
  agent TEXT PRIMARY KEY, input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0,
  turns INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

fn role_str(r: Role) -> &'static str {
    match r {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
        Role::System => "system",
    }
}

fn parse_role(s: &str) -> Role {
    match s {
        "user" => Role::User,
        "tool" => Role::Tool,
        "system" => Role::System,
        _ => Role::Assistant,
    }
}

fn state_str(s: ThreadState) -> &'static str {
    match s {
        ThreadState::Idle => "idle",
        ThreadState::Running => "running",
        ThreadState::Error => "error",
    }
}

fn parse_state(s: &str) -> ThreadState {
    match s {
        "running" => ThreadState::Running,
        "error" => ThreadState::Error,
        _ => ThreadState::Idle,
    }
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA)?;
        // Migração: colunas de aparência/preferência do projeto (bancos antigos).
        for col in ["icon TEXT", "color TEXT", "default_agent TEXT"] {
            match conn.execute(&format!("ALTER TABLE projects ADD COLUMN {col}"), []) {
                Err(rusqlite::Error::SqliteFailure(_, Some(m))) if m.contains("duplicate column") => {}
                r => {
                    r?;
                }
            }
        }
        // Threads que estavam rodando quando o daemon caiu voltam a idle.
        conn.execute("UPDATE threads SET state='idle' WHERE state='running'", [])?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ----- projetos -----

    pub fn add_project(&self, path: &str, name: Option<&str>) -> Result<Project> {
        self.add_project_with(path, name, ProjectMeta::default())
    }

    pub fn add_project_with(
        &self,
        path: &str,
        name: Option<&str>,
        meta: ProjectMeta,
    ) -> Result<Project> {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(CoreError::Invalid(
                "caminho do projeto deve ser absoluto".into(),
            ));
        }
        if let Some(c) = &meta.color {
            let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
            if !ok {
                return Err(CoreError::Invalid(format!("cor inválida: {c}")));
            }
        }
        let name = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| path.to_string());
        let proj = Project {
            id: new_id(),
            name,
            path: path.to_string(),
            created_at: now_ms(),
            icon: meta.icon,
            color: meta.color,
            default_agent: meta.default_agent,
        };
        self.db().execute(
            "INSERT INTO projects(id,name,path,created_at,icon,color,default_agent) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                proj.id,
                proj.name,
                proj.path,
                proj.created_at,
                proj.icon,
                proj.color,
                proj.default_agent.map(|a| a.as_str())
            ],
        )?;
        Ok(proj)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let db = self.db();
        let mut st = db.prepare("SELECT id,name,path,created_at,icon,color,default_agent FROM projects ORDER BY name")?;
        let rows = st.query_map([], |r| {
Self::row_to_project(r)
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn row_to_project(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
        let agent: Option<String> = r.get(6)?;
        Ok(Project {
            id: r.get(0)?,
            name: r.get(1)?,
            path: r.get(2)?,
            created_at: r.get(3)?,
            icon: r.get(4)?,
            color: r.get(5)?,
            default_agent: agent.as_deref().and_then(AgentKind::parse),
        })
    }

    pub fn get_project(&self, id: &str) -> Result<Project> {
        self.db()
            .query_row(
                "SELECT id,name,path,created_at,icon,color,default_agent FROM projects WHERE id=?1",
                [id],
                |r| {
Self::row_to_project(r)
                },
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("projeto {id}")))
    }

    pub fn remove_project(&self, id: &str) -> Result<()> {
        let n = self
            .db()
            .execute("DELETE FROM projects WHERE id=?1", [id])?;
        if n == 0 {
            return Err(CoreError::NotFound(format!("projeto {id}")));
        }
        Ok(())
    }

    // ----- threads -----

    pub fn create_thread(
        &self,
        project_id: &str,
        worktree_path: &str,
        agent: AgentKind,
        title: Option<&str>,
    ) -> Result<Thread> {
        self.get_project(project_id)?;
        let t = Thread {
            id: new_id(),
            project_id: project_id.into(),
            worktree_path: worktree_path.into(),
            agent,
            title: title.unwrap_or("Nova thread").into(),
            agent_session_id: None,
            state: ThreadState::Idle,
            created_at: now_ms(),
        };
        self.db().execute(
            "INSERT INTO threads(id,project_id,worktree_path,agent,title,agent_session_id,state,created_at)
             VALUES (?1,?2,?3,?4,?5,NULL,?6,?7)",
            params![t.id, t.project_id, t.worktree_path, agent.as_str(), t.title, state_str(t.state), t.created_at],
        )?;
        Ok(t)
    }

    fn row_to_thread(r: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
        let agent: String = r.get(3)?;
        let state: String = r.get(6)?;
        Ok(Thread {
            id: r.get(0)?,
            project_id: r.get(1)?,
            worktree_path: r.get(2)?,
            agent: AgentKind::parse(&agent).unwrap_or(AgentKind::Claude),
            title: r.get(4)?,
            agent_session_id: r.get(5)?,
            state: parse_state(&state),
            created_at: r.get(7)?,
        })
    }

    const THREAD_COLS: &'static str =
        "id,project_id,worktree_path,agent,title,agent_session_id,state,created_at";

    pub fn list_threads(
        &self,
        project_id: &str,
        worktree_path: Option<&str>,
    ) -> Result<Vec<Thread>> {
        let db = self.db();
        let sql = format!(
            "SELECT {} FROM threads WHERE project_id=?1 AND (?2 IS NULL OR worktree_path=?2) ORDER BY created_at DESC",
            Self::THREAD_COLS
        );
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map(params![project_id, worktree_path], Self::row_to_thread)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn get_thread(&self, id: &str) -> Result<Thread> {
        let sql = format!("SELECT {} FROM threads WHERE id=?1", Self::THREAD_COLS);
        self.db()
            .query_row(&sql, [id], Self::row_to_thread)
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("thread {id}")))
    }

    pub fn delete_thread(&self, id: &str) -> Result<()> {
        self.db().execute("DELETE FROM threads WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn set_thread_state(&self, id: &str, state: ThreadState) -> Result<()> {
        self.db().execute(
            "UPDATE threads SET state=?2 WHERE id=?1",
            params![id, state_str(state)],
        )?;
        Ok(())
    }

    pub fn set_thread_session(&self, id: &str, session: &str) -> Result<()> {
        self.db().execute(
            "UPDATE threads SET agent_session_id=?2 WHERE id=?1",
            params![id, session],
        )?;
        Ok(())
    }

    pub fn set_thread_title(&self, id: &str, title: &str) -> Result<()> {
        self.db().execute(
            "UPDATE threads SET title=?2 WHERE id=?1",
            params![id, title],
        )?;
        Ok(())
    }

    // ----- mensagens -----

    pub fn add_message(&self, thread_id: &str, role: Role, content: &str) -> Result<Message> {
        let m = Message {
            id: new_id(),
            thread_id: thread_id.into(),
            role,
            content: content.into(),
            created_at: now_ms(),
        };
        self.db().execute(
            "INSERT INTO messages(id,thread_id,role,content,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![m.id, m.thread_id, role_str(role), m.content, m.created_at],
        )?;
        Ok(m)
    }

    pub fn messages(&self, thread_id: &str) -> Result<Vec<Message>> {
        let db = self.db();
        let mut st = db.prepare(
            "SELECT id,thread_id,role,content,created_at FROM messages WHERE thread_id=?1 ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([thread_id], |r| {
            let role: String = r.get(2)?;
            Ok(Message {
                id: r.get(0)?,
                thread_id: r.get(1)?,
                role: parse_role(&role),
                content: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    // ----- uso -----

    pub fn record_usage(&self, agent: AgentKind, input: u64, output: u64, cost: f64) -> Result<()> {
        self.db().execute(
            "INSERT INTO usage(agent,input_tokens,output_tokens,cost_usd,turns) VALUES (?1,?2,?3,?4,1)
             ON CONFLICT(agent) DO UPDATE SET input_tokens=input_tokens+?2, output_tokens=output_tokens+?3,
             cost_usd=cost_usd+?4, turns=turns+1",
            params![agent.as_str(), input as i64, output as i64, cost],
        )?;
        Ok(())
    }

    pub fn usage(&self, agent: AgentKind) -> Result<UsageTotals> {
        Ok(self
            .db()
            .query_row(
                "SELECT input_tokens,output_tokens,cost_usd,turns FROM usage WHERE agent=?1",
                [agent.as_str()],
                |r| {
                    Ok(UsageTotals {
                        input_tokens: r.get::<_, i64>(0)? as u64,
                        output_tokens: r.get::<_, i64>(1)? as u64,
                        cost_usd: r.get(2)?,
                        turns: r.get::<_, i64>(3)? as u64,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    // ----- configurações -----

    pub fn settings(&self) -> Result<Settings> {
        let raw: Option<String> = self
            .db()
            .query_row("SELECT value FROM settings WHERE key='app'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let v = serde_json::to_string(s).map_err(|e| CoreError::Invalid(e.to_string()))?;
        self.db().execute(
            "INSERT INTO settings(key,value) VALUES ('app',?1) ON CONFLICT(key) DO UPDATE SET value=?1",
            [v],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with_project() -> (Store, Project) {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/demo", None).unwrap();
        (s, p)
    }

    #[test]
    fn project_meta_roundtrip_and_validation() {
        let s = Store::in_memory().unwrap();
        let meta = ProjectMeta {
            icon: Some("rocket".into()),
            color: Some("#5266eb".into()),
            default_agent: Some(AgentKind::Codex),
        };
        let p = s.add_project_with("/tmp/meta", Some("  Meu App "), meta).unwrap();
        assert_eq!(p.name, "Meu App");
        assert_eq!(s.get_project(&p.id).unwrap(), p);
        assert_eq!(s.get_project(&p.id).unwrap().default_agent, Some(AgentKind::Codex));
        let bad = ProjectMeta { color: Some("blue".into()), ..Default::default() };
        assert!(matches!(s.add_project_with("/tmp/x", None, bad), Err(CoreError::Invalid(_))));
        // nome em branco cai no nome da pasta
        assert_eq!(s.add_project_with("/tmp/pasta", Some(" "), ProjectMeta::default()).unwrap().name, "pasta");
    }

    #[test]
    fn migrates_legacy_projects_table() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL);
             INSERT INTO projects VALUES ('a','velho','/tmp/velho',1);",
        )
        .unwrap();
        let s = Store::init(conn).unwrap();
        let p = s.get_project("a").unwrap();
        assert_eq!((p.icon, p.color, p.default_agent), (None, None, None));
    }

    #[test]
    fn project_crud() {
        let (s, p) = store_with_project();
        assert_eq!(p.name, "demo");
        assert_eq!(s.list_projects().unwrap(), vec![p.clone()]);
        assert!(
            s.add_project("/tmp/demo", None).is_err(),
            "caminho duplicado"
        );
        assert!(matches!(
            s.add_project("rel/path", None),
            Err(CoreError::Invalid(_))
        ));
        s.remove_project(&p.id).unwrap();
        assert!(s.list_projects().unwrap().is_empty());
        assert!(matches!(
            s.remove_project(&p.id),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn threads_and_messages_cascade() {
        let (s, p) = store_with_project();
        let t = s
            .create_thread(&p.id, "/tmp/demo", AgentKind::Codex, None)
            .unwrap();
        s.create_thread(&p.id, "/tmp/other", AgentKind::Claude, Some("x"))
            .unwrap();
        assert_eq!(s.list_threads(&p.id, None).unwrap().len(), 2);
        assert_eq!(
            s.list_threads(&p.id, Some("/tmp/demo")).unwrap(),
            vec![t.clone()]
        );

        s.add_message(&t.id, Role::User, "oi").unwrap();
        s.add_message(&t.id, Role::Assistant, "olá").unwrap();
        let msgs = s.messages(&t.id).unwrap();
        assert_eq!(
            msgs.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["oi", "olá"]
        );

        s.set_thread_session(&t.id, "sess-1").unwrap();
        s.set_thread_state(&t.id, ThreadState::Running).unwrap();
        let t2 = s.get_thread(&t.id).unwrap();
        assert_eq!(t2.agent_session_id.as_deref(), Some("sess-1"));
        assert_eq!(t2.state, ThreadState::Running);

        s.remove_project(&p.id).unwrap();
        assert!(s.messages(&t.id).unwrap().is_empty());
        assert!(s.get_thread(&t.id).is_err());
    }

    #[test]
    fn create_thread_requires_project() {
        let s = Store::in_memory().unwrap();
        assert!(s
            .create_thread("nope", "/x", AgentKind::Claude, None)
            .is_err());
    }

    #[test]
    fn usage_accumulates() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.usage(AgentKind::Claude).unwrap(), UsageTotals::default());
        s.record_usage(AgentKind::Claude, 10, 5, 0.5).unwrap();
        s.record_usage(AgentKind::Claude, 1, 1, 0.25).unwrap();
        let u = s.usage(AgentKind::Claude).unwrap();
        assert_eq!((u.input_tokens, u.output_tokens, u.turns), (11, 6, 2));
        assert!((u.cost_usd - 0.75).abs() < 1e-9);
    }

    #[test]
    fn settings_default_and_persist() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.settings().unwrap(), Settings::default());
        let st = Settings {
            default_agent: AgentKind::Gemini,
            ..Settings::default()
        };
        s.save_settings(&st).unwrap();
        assert_eq!(s.settings().unwrap(), st);
    }

    #[test]
    fn running_threads_reset_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("a.db");
        let id = {
            let s = Store::open(&db).unwrap();
            let p = s.add_project("/tmp/x", None).unwrap();
            let t = s
                .create_thread(&p.id, "/tmp/x", AgentKind::Claude, None)
                .unwrap();
            s.set_thread_state(&t.id, ThreadState::Running).unwrap();
            t.id
        };
        let s = Store::open(&db).unwrap();
        assert_eq!(s.get_thread(&id).unwrap().state, ThreadState::Idle);
    }
}
