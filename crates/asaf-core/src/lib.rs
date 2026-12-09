//! Domínio e persistência (SQLite): projetos, threads, mensagens, uso, configurações.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use asaf_protocol::{
    AgentKind, Message, Project, ProjectMeta, ReviewResult, ReviewVerdict, Role, Settings,
    StageConfigs, Task, TaskArtifact, TaskAttachment, TaskEvent, TaskPriority, TaskStage,
    TaskStatus, TaskThreadRef, Thread, ThreadState, UsageTotals,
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

pub fn new_id() -> String {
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
CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  number INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
  base_branch TEXT NOT NULL, priority TEXT NOT NULL, stage TEXT NOT NULL, status TEXT NOT NULL,
  queue_pos INTEGER NOT NULL, branch TEXT, worktree_path TEXT, agent_config TEXT,
  review_attempts INTEGER NOT NULL DEFAULT 0, pr_number INTEGER, pr_url TEXT, pr_state TEXT,
  error TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
  UNIQUE(project_id, number)
);
CREATE TABLE IF NOT EXISTS task_attachments (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  name TEXT NOT NULL, mime TEXT NOT NULL, size INTEGER NOT NULL, path TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS task_events (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, message TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_task_events_task ON task_events(task_id, created_at);
CREATE TABLE IF NOT EXISTS task_artifacts (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  stage TEXT NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL,
  content TEXT NOT NULL, thread_id TEXT, created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_task_artifacts_task ON task_artifacts(task_id, kind, version);
CREATE TABLE IF NOT EXISTS thread_usage (
 thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
 input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
 cost_usd REAL NOT NULL DEFAULT 0, reports INTEGER NOT NULL DEFAULT 0, cost_reports INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS task_pr_summary (
 task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE, summary TEXT NOT NULL
);
"#;

/// Tipos de artefato aceitos (`task_artifacts.kind`).
pub const ARTIFACT_KINDS: [&str; 7] = [
    "research",
    "plan",
    "feedback",
    "implementation",
    "review",
    "pr_body",
    "pr_feedback",
];

/// Insere um artefato dentro da transação do chamador.
fn insert_artifact(
    conn: &Connection,
    task_id: &str,
    stage: TaskStage,
    kind: &str,
    content: &str,
    thread_id: Option<&str>,
) -> Result<TaskArtifact> {
    let version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version),0)+1 FROM task_artifacts WHERE task_id=?1 AND kind=?2",
        params![task_id, kind],
        |r| r.get(0),
    )?;
    let art = TaskArtifact {
        id: new_id(),
        task_id: task_id.into(),
        stage,
        kind: kind.into(),
        version,
        content: content.into(),
        thread_id: thread_id.map(str::to_string),
        created_at: now_ms(),
    };
    conn.execute(
        "INSERT INTO task_artifacts(id,task_id,stage,kind,version,content,thread_id,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            art.id,
            art.task_id,
            art.stage.as_str(),
            art.kind,
            art.version,
            art.content,
            art.thread_id,
            art.created_at
        ],
    )?;
    Ok(art)
}

/// Adiciona uma coluna se ela ainda não existir (migração de bancos antigos).
fn add_column(conn: &Connection, table: &str, col: &str) -> Result<()> {
    match conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col}"), []) {
        Err(rusqlite::Error::SqliteFailure(_, Some(m))) if m.contains("duplicate column") => Ok(()),
        r => {
            r?;
            Ok(())
        }
    }
}

/// Erro `NotFound` se a task não existir.
fn ensure_task(conn: &Connection, id: &str) -> Result<()> {
    conn.query_row("SELECT 1 FROM tasks WHERE id=?1", [id], |_| Ok(()))
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("task {id}")))
}

/// Tasks em `running` voltam para `queued` (o daemon caiu no meio de uma etapa).
fn requeue_running(conn: &Connection) -> Result<usize> {
    let mut st = conn.prepare("SELECT id FROM tasks WHERE status='running'")?;
    let ids: Vec<String> = st
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    drop(st);
    for id in &ids {
        conn.execute(
            "UPDATE tasks SET status='queued', updated_at=?2 WHERE id=?1",
            params![id, now_ms()],
        )?;
        add_event(conn, id, "requeued", "daemon reiniciou: voltou para a fila")?;
    }
    Ok(ids.len())
}

fn row_to_artifact(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskArtifact> {
    let stage: String = r.get(2)?;
    Ok(TaskArtifact {
        id: r.get(0)?,
        task_id: r.get(1)?,
        stage: TaskStage::parse(&stage).unwrap_or(TaskStage::Backlog),
        kind: r.get(3)?,
        version: r.get(4)?,
        content: r.get(5)?,
        thread_id: r.get(6)?,
        created_at: r.get(7)?,
    })
}

const ARTIFACT_COLS: &str = "id,task_id,stage,kind,version,content,thread_id,created_at";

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

// ----- tasks: tipos de entrada e helpers -----

/// Dados para criar uma task. Validação (título, raia inicial, projeto) fica no Store.
#[derive(Debug, Clone)]
pub struct NewTask {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub base_branch: String,
    pub priority: TaskPriority,
    pub stage: TaskStage,
}

/// Alterações parciais de uma task (`None` = não altera).
#[derive(Debug, Clone, Default)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub base_branch: Option<String>,
    pub priority: Option<TaskPriority>,
    /// `Some(None)` limpa o campo.
    pub agent_config: Option<Option<serde_json::Value>>,
}

const TASK_COLS: &str = "id,number,project_id,title,description,base_branch,priority,stage,status,queue_pos,branch,worktree_path,agent_config,review_attempts,pr_number,pr_url,pr_state,error,created_at,updated_at";

/// Fase 1: só a raia `todo` gera status `queued`; as demais ficam `idle`.
fn initial_status(stage: TaskStage) -> TaskStatus {
    if stage == TaskStage::Todo {
        TaskStatus::Queued
    } else {
        TaskStatus::Idle
    }
}

fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let priority: String = r.get(6)?;
    let stage: String = r.get(7)?;
    let status: String = r.get(8)?;
    let agent_config: Option<String> = r.get(12)?;
    Ok(Task {
        usage: Default::default(),
        pr_summary: None,
        id: r.get(0)?,
        number: r.get(1)?,
        project_id: r.get(2)?,
        title: r.get(3)?,
        description: r.get(4)?,
        base_branch: r.get(5)?,
        priority: TaskPriority::parse(&priority).unwrap_or(TaskPriority::Medium),
        stage: TaskStage::parse(&stage).unwrap_or(TaskStage::Backlog),
        status: TaskStatus::parse(&status).unwrap_or(TaskStatus::Idle),
        queue_pos: r.get(9)?,
        branch: r.get(10)?,
        worktree_path: r.get(11)?,
        agent_config: agent_config.and_then(|s| serde_json::from_str(&s).ok()),
        review_attempts: r.get(13)?,
        pr_number: r.get(14)?,
        pr_url: r.get(15)?,
        pr_state: r.get(16)?,
        error: r.get(17)?,
        created_at: r.get(18)?,
        updated_at: r.get(19)?,
        attachments: vec![],
    })
}

fn row_to_attachment(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskAttachment> {
    Ok(TaskAttachment {
        id: r.get(0)?,
        task_id: r.get(1)?,
        name: r.get(2)?,
        mime: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        path: r.get(5)?,
        created_at: r.get(6)?,
    })
}

fn row_to_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskEvent> {
    Ok(TaskEvent {
        id: r.get(0)?,
        task_id: r.get(1)?,
        kind: r.get(2)?,
        message: r.get(3)?,
        created_at: r.get(4)?,
    })
}

fn load_attachments(conn: &Connection, task_id: &str) -> Result<Vec<TaskAttachment>> {
    let mut st = conn.prepare(
        "SELECT id,task_id,name,mime,size,path,created_at FROM task_attachments WHERE task_id=?1 ORDER BY created_at, rowid",
    )?;
    let rows = st.query_map([task_id], row_to_attachment)?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn load_task(conn: &Connection, id: &str) -> Result<Task> {
    let sql = format!("SELECT {} FROM tasks WHERE id=?1", TASK_COLS);
    let mut task = conn
        .query_row(&sql, [id], row_to_task)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("task {id}")))?;
    task.attachments = load_attachments(conn, id)?;
    load_metrics(conn, &mut task)?;
    Ok(task)
}

fn usage_for(
    conn: &Connection,
    id: &str,
    stage: Option<&str>,
    agent: Option<&str>,
) -> Result<asaf_protocol::TaskUsage> {
    Ok(conn.query_row("SELECT COALESCE(SUM(u.input_tokens),0),COALESCE(SUM(u.output_tokens),0),COALESCE(SUM(u.cost_usd),0),
        COALESCE(SUM(u.reports),0),COALESCE(SUM(u.cost_reports),0),
        COALESCE(SUM(CASE WHEN u.thread_id IS NULL AND EXISTS(SELECT 1 FROM messages m WHERE m.thread_id=t.id AND m.role='user') THEN 1 ELSE 0 END),0)
        FROM threads t LEFT JOIN thread_usage u ON u.thread_id=t.id
        WHERE t.task_id=?1 AND (?2 IS NULL OR t.stage=?2) AND (?3 IS NULL OR t.agent=?3)", params![id,stage,agent],|r| {
        let reports:i64=r.get(3)?; let cost_reports:i64=r.get(4)?;
        Ok(asaf_protocol::TaskUsage {input_tokens:r.get::<_,i64>(0)? as u64,output_tokens:r.get::<_,i64>(1)? as u64,
            cost_usd:if cost_reports>0 {Some(r.get(2)?)}else{None},reports:reports as u64,cost_reports:cost_reports as u64,unreported_threads:r.get::<_,i64>(5)? as u64})
    })?)
}

fn load_metrics(conn: &Connection, t: &mut Task) -> Result<()> {
    t.usage = usage_for(conn, &t.id, None, None)?;
    let raw: Option<String> = conn
        .query_row(
            "SELECT summary FROM task_pr_summary WHERE task_id=?1",
            [&t.id],
            |r| r.get(0),
        )
        .optional()?;
    t.pr_summary = raw.and_then(|s| serde_json::from_str(&s).ok());
    Ok(())
}

fn cache_pr_summary(conn: &Connection, id: &str, pr: &asaf_protocol::PrDetail) -> Result<()> {
    let summary = asaf_protocol::PrSummary {
        checked_at: now_ms(),
        mergeable: pr.mergeable.clone(),
        review_decision: pr.review_decision.clone(),
        checks: pr.checks.clone(),
    };
    conn.execute("INSERT INTO task_pr_summary(task_id,summary) VALUES (?1,?2) ON CONFLICT(task_id) DO UPDATE SET summary=excluded.summary",
        params![id,serde_json::to_string(&summary).map_err(|e|CoreError::Invalid(e.to_string()))?])?;
    Ok(())
}

fn add_event(conn: &Connection, task_id: &str, kind: &str, message: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO task_events(id,task_id,kind,message,created_at) VALUES (?1,?2,?3,?4,?5)",
        params![new_id(), task_id, kind, message, now_ms()],
    )?;
    Ok(())
}

/// Ids da raia `stage` em ordem, sem `exclude`.
fn lane_ids(conn: &Connection, stage: TaskStage, exclude: Option<&str>) -> Result<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT id FROM tasks WHERE stage=?1 AND (?2 IS NULL OR id<>?2) ORDER BY queue_pos, created_at, rowid",
    )?;
    let rows = st.query_map(params![stage.as_str(), exclude], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Grava `queue_pos` = índice na lista.
fn renumber_lane(conn: &Connection, ids: &[String]) -> Result<()> {
    for (i, id) in ids.iter().enumerate() {
        conn.execute(
            "UPDATE tasks SET queue_pos=?2 WHERE id=?1",
            params![id, i as i64],
        )?;
    }
    Ok(())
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
        // Migrações tolerantes (bancos antigos ganham as colunas novas).
        for col in [
            "icon TEXT",
            "color TEXT",
            "default_agent TEXT",
            "pipeline_config TEXT",
        ] {
            add_column(&conn, "projects", col)?;
        }
        for col in ["task_id TEXT", "stage TEXT"] {
            add_column(&conn, "threads", col)?;
        }
        conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_threads_task ON threads(task_id);")?;
        // Threads que estavam rodando quando o daemon caiu voltam a idle.
        conn.execute("UPDATE threads SET state='idle' WHERE state='running'", [])?;
        // Tasks em execução voltam para a fila (a etapa é refeita pelo scheduler).
        requeue_running(&conn)?;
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
            let ok =
                c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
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
        let pipeline_json = meta
            .pipeline_config
            .as_ref()
            .map(|c| serde_json::to_string(c).map_err(|e| CoreError::Invalid(e.to_string())))
            .transpose()?;
        let proj = Project {
            id: new_id(),
            name,
            path: path.to_string(),
            created_at: now_ms(),
            icon: meta.icon,
            color: meta.color,
            default_agent: meta.default_agent,
            pipeline_config: meta.pipeline_config,
        };
        self.db().execute(
            "INSERT INTO projects(id,name,path,created_at,icon,color,default_agent,pipeline_config) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                proj.id,
                proj.name,
                proj.path,
                proj.created_at,
                proj.icon,
                proj.color,
                proj.default_agent.map(|a| a.as_str()),
                pipeline_json
            ],
        )?;
        Ok(proj)
    }

    const PROJECT_COLS: &'static str =
        "id,name,path,created_at,icon,color,default_agent,pipeline_config";

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let db = self.db();
        let sql = format!("SELECT {} FROM projects ORDER BY name", Self::PROJECT_COLS);
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map([], Self::row_to_project)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn row_to_project(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
        let agent: Option<String> = r.get(6)?;
        let pipeline: Option<String> = r.get(7)?;
        Ok(Project {
            id: r.get(0)?,
            name: r.get(1)?,
            path: r.get(2)?,
            created_at: r.get(3)?,
            icon: r.get(4)?,
            color: r.get(5)?,
            default_agent: agent.as_deref().and_then(AgentKind::parse),
            // JSON inválido gravado à mão: trata como "sem configuração de pipeline"
            pipeline_config: pipeline.and_then(|s| serde_json::from_str::<StageConfigs>(&s).ok()),
        })
    }

    pub fn get_project(&self, id: &str) -> Result<Project> {
        let sql = format!("SELECT {} FROM projects WHERE id=?1", Self::PROJECT_COLS);
        self.db()
            .query_row(&sql, [id], Self::row_to_project)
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

    pub fn set_project_pipeline(&self, id: &str, config: Option<StageConfigs>) -> Result<Project> {
        let value = config
            .map(|c| serde_json::to_string(&c))
            .transpose()
            .map_err(|e| CoreError::Invalid(e.to_string()))?;
        let changed = self.db().execute(
            "UPDATE projects SET pipeline_config=?2 WHERE id=?1",
            params![id, value],
        )?;
        if changed == 0 {
            return Err(CoreError::NotFound(format!("project {id}")));
        }
        self.get_project(id)
    }

    pub fn cache_task_pr_summary(&self, id: &str, pr: &asaf_protocol::PrDetail) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        ensure_task(&tx, id)?;
        cache_pr_summary(&tx, id, pr)?;
        tx.execute(
            "UPDATE tasks SET updated_at=MAX(updated_at+1,?2) WHERE id=?1",
            params![id, now_ms()],
        )?;
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    // ----- threads -----

    /// Thread livre (conversa do usuário, sem task).
    pub fn create_thread(
        &self,
        project_id: &str,
        worktree_path: &str,
        agent: AgentKind,
        title: Option<&str>,
    ) -> Result<Thread> {
        self.insert_thread(project_id, worktree_path, agent, title, None)
    }

    /// Thread de uma etapa de pipeline da task `task_id` (some de `list_threads`).
    pub fn create_task_thread(
        &self,
        project_id: &str,
        task_id: &str,
        stage: TaskStage,
        worktree_path: &str,
        agent: AgentKind,
        title: Option<&str>,
    ) -> Result<Thread> {
        self.get_task(task_id)?;
        self.insert_thread(
            project_id,
            worktree_path,
            agent,
            title,
            Some((task_id, stage)),
        )
    }

    fn insert_thread(
        &self,
        project_id: &str,
        worktree_path: &str,
        agent: AgentKind,
        title: Option<&str>,
        task: Option<(&str, TaskStage)>,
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
            task_id: task.map(|(id, _)| id.to_string()),
            stage: task.map(|(_, s)| s),
        };
        self.db().execute(
            "INSERT INTO threads(id,project_id,worktree_path,agent,title,agent_session_id,state,created_at,task_id,stage)
             VALUES (?1,?2,?3,?4,?5,NULL,?6,?7,?8,?9)",
            params![
                t.id,
                t.project_id,
                t.worktree_path,
                agent.as_str(),
                t.title,
                state_str(t.state),
                t.created_at,
                t.task_id,
                t.stage.map(|s| s.as_str())
            ],
        )?;
        Ok(t)
    }

    fn row_to_thread(r: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
        let agent: String = r.get(3)?;
        let state: String = r.get(6)?;
        let stage: Option<String> = r.get(9)?;
        Ok(Thread {
            id: r.get(0)?,
            project_id: r.get(1)?,
            worktree_path: r.get(2)?,
            agent: AgentKind::parse(&agent).unwrap_or(AgentKind::Claude),
            title: r.get(4)?,
            agent_session_id: r.get(5)?,
            state: parse_state(&state),
            created_at: r.get(7)?,
            task_id: r.get(8)?,
            stage: stage.as_deref().and_then(TaskStage::parse),
        })
    }

    const THREAD_COLS: &'static str =
        "id,project_id,worktree_path,agent,title,agent_session_id,state,created_at,task_id,stage";

    /// Threads livres do projeto (threads de task ficam em `list_task_threads`).
    pub fn list_threads(
        &self,
        project_id: &str,
        worktree_path: Option<&str>,
    ) -> Result<Vec<Thread>> {
        let db = self.db();
        let sql = format!(
            "SELECT {} FROM threads WHERE project_id=?1 AND task_id IS NULL AND (?2 IS NULL OR worktree_path=?2) ORDER BY created_at DESC",
            Self::THREAD_COLS
        );
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map(params![project_id, worktree_path], Self::row_to_thread)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Threads de etapas da task, em ordem cronológica.
    pub fn list_task_threads(&self, task_id: &str) -> Result<Vec<TaskThreadRef>> {
        let db = self.db();
        let mut st = db.prepare(
            "SELECT id,stage,state,agent,created_at FROM threads
             WHERE task_id=?1 AND stage IS NOT NULL ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([task_id], |r| {
            let stage: String = r.get(1)?;
            let state: String = r.get(2)?;
            let agent: String = r.get(3)?;
            Ok(TaskThreadRef {
                id: r.get(0)?,
                stage: TaskStage::parse(&stage).unwrap_or(TaskStage::Backlog),
                state: parse_state(&state),
                agent: AgentKind::parse(&agent).unwrap_or(AgentKind::Claude),
                created_at: r.get(4)?,
            })
        })?;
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

    // ----- tasks -----

    pub fn list_tasks(&self, project_id: Option<&str>) -> Result<Vec<Task>> {
        let db = self.db();
        let mut tasks: Vec<Task> = {
            let sql = format!(
                "SELECT {} FROM tasks WHERE ?1 IS NULL OR project_id=?1 ORDER BY queue_pos, created_at, rowid",
                TASK_COLS
            );
            let mut st = db.prepare(&sql)?;
            let rows = st.query_map([project_id], row_to_task)?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for t in &mut tasks {
            t.attachments = load_attachments(&db, &t.id)?;
            load_metrics(&db, t)?;
        }
        Ok(tasks)
    }

    pub fn get_task(&self, id: &str) -> Result<Task> {
        load_task(&self.db(), id)
    }

    /// Histórico da task em ordem cronológica.
    pub fn task_events(&self, task_id: &str) -> Result<Vec<TaskEvent>> {
        self.get_task(task_id)?;
        let db = self.db();
        let mut st = db.prepare(
            "SELECT id,task_id,kind,message,created_at FROM task_events WHERE task_id=?1 ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([task_id], row_to_event)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn create_task(&self, new: NewTask) -> Result<Task> {
        self.create_task_with_config(new, None)
    }

    pub fn create_task_with_config(
        &self,
        new: NewTask,
        config: Option<StageConfigs>,
    ) -> Result<Task> {
        let title = new.title.trim().to_string();
        if title.is_empty() {
            return Err(CoreError::Invalid("título obrigatório".into()));
        }
        if !matches!(new.stage, TaskStage::Backlog | TaskStage::Todo) {
            return Err(CoreError::Invalid(
                "a task só pode ser criada em backlog ou todo".into(),
            ));
        }
        if new.base_branch.trim().is_empty() {
            return Err(CoreError::Invalid("branch base obrigatória".into()));
        }
        self.get_project(&new.project_id)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let number: i64 = tx.query_row(
            "SELECT COALESCE(MAX(number),0)+1 FROM tasks WHERE project_id=?1",
            [new.project_id.as_str()],
            |r| r.get(0),
        )?;
        let queue_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(queue_pos)+1,0) FROM tasks WHERE stage=?1",
            [new.stage.as_str()],
            |r| r.get(0),
        )?;
        let status = initial_status(new.stage);
        let id = new_id();
        let now = now_ms();
        tx.execute(
            "INSERT INTO tasks(id,number,project_id,title,description,base_branch,priority,stage,status,queue_pos,created_at,updated_at,agent_config)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,?12)",
            params![
                id,
                number,
                new.project_id,
                title,
                new.description,
                new.base_branch.trim(),
                new.priority.as_str(),
                new.stage.as_str(),
                status.as_str(),
                queue_pos,
                now,
                config.map(|c|serde_json::to_string(&c)).transpose().map_err(|e|CoreError::Invalid(e.to_string()))?
            ],
        )?;
        add_event(
            &tx,
            &id,
            "created",
            &format!("criada na raia {}", new.stage.as_str()),
        )?;
        let task = load_task(&tx, &id)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn update_task(&self, id: &str, patch: TaskPatch) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut task = load_task(&tx, id)?;
        let mut changed: Vec<&str> = vec![];
        if let Some(t) = patch.title {
            let t = t.trim();
            if t.is_empty() {
                return Err(CoreError::Invalid("título obrigatório".into()));
            }
            task.title = t.to_string();
            changed.push("título");
        }
        if let Some(d) = patch.description {
            task.description = d;
            changed.push("descrição");
        }
        if let Some(b) = patch.base_branch {
            let b = b.trim();
            if b.is_empty() {
                return Err(CoreError::Invalid("branch base obrigatória".into()));
            }
            task.base_branch = b.to_string();
            changed.push("branch base");
        }
        if let Some(p) = patch.priority {
            task.priority = p;
            changed.push("prioridade");
        }
        if let Some(c) = patch.agent_config {
            task.agent_config = c;
            changed.push("agente");
        }
        task.updated_at = now_ms();
        tx.execute(
            "UPDATE tasks SET title=?2, description=?3, base_branch=?4, priority=?5, agent_config=?6, updated_at=?7
             WHERE id=?1",
            params![
                id,
                task.title,
                task.description,
                task.base_branch,
                task.priority.as_str(),
                task.agent_config.as_ref().map(|v| v.to_string()),
                task.updated_at
            ],
        )?;
        let msg = if changed.is_empty() {
            "atualizada".to_string()
        } else {
            format!("alterada: {}", changed.join(", "))
        };
        add_event(&tx, id, "updated", &msg)?;
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Muda a raia e posiciona a task antes de `before_id` (ou no fim). Renumera
    /// `queue_pos` das raias de origem e destino.
    pub fn move_task(&self, id: &str, stage: TaskStage, before_id: Option<&str>) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let from_str: String = tx
            .query_row("SELECT stage FROM tasks WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("task {id}")))?;
        let from = TaskStage::parse(&from_str).unwrap_or(TaskStage::Backlog);
        if before_id == Some(id) {
            return Err(CoreError::Invalid(
                "before_id não pode ser a própria task".into(),
            ));
        }
        let mut lane = lane_ids(&tx, stage, Some(id))?;
        let pos = match before_id {
            Some(b) => lane.iter().position(|x| x == b).ok_or_else(|| {
                CoreError::Invalid(format!("before_id {b} não está na raia {}", stage.as_str()))
            })?,
            None => lane.len(),
        };
        lane.insert(pos, id.to_string());
        renumber_lane(&tx, &lane)?;
        if from == stage {
            // Reordenar muda apenas a posição: preserva execução, aprovação e erro.
            tx.execute(
                "UPDATE tasks SET updated_at=?2 WHERE id=?1",
                params![id, now_ms()],
            )?;
        } else {
            tx.execute(
                "UPDATE tasks SET stage=?2, status=?3, error=NULL, updated_at=?4 WHERE id=?1",
                params![id, stage.as_str(), initial_status(stage).as_str(), now_ms()],
            )?;
        }
        if from != stage {
            let src = lane_ids(&tx, from, None)?;
            renumber_lane(&tx, &src)?;
            add_event(
                &tx,
                id,
                "moved",
                &format!("{} → {}", from.as_str(), stage.as_str()),
            )?;
        } else {
            add_event(
                &tx,
                id,
                "moved",
                &format!("reordenada na raia {}", stage.as_str()),
            )?;
        }
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Remove a task (anexos e histórico saem em cascata; arquivos ficam a cargo do chamador).
    pub fn delete_task(&self, id: &str) -> Result<()> {
        let n = self.db().execute("DELETE FROM tasks WHERE id=?1", [id])?;
        if n == 0 {
            return Err(CoreError::NotFound(format!("task {id}")));
        }
        Ok(())
    }

    /// Registra um anexo já copiado para disco e o evento `attachment_added`.
    pub fn add_attachment(&self, att: &TaskAttachment) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let n = tx.execute(
            "UPDATE tasks SET updated_at=?2 WHERE id=?1",
            params![att.task_id, now_ms()],
        )?;
        if n == 0 {
            return Err(CoreError::NotFound(format!("task {}", att.task_id)));
        }
        tx.execute(
            "INSERT INTO task_attachments(id,task_id,name,mime,size,path,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                att.id,
                att.task_id,
                att.name,
                att.mime,
                att.size as i64,
                att.path,
                att.created_at
            ],
        )?;
        add_event(&tx, &att.task_id, "attachment_added", &att.name)?;
        tx.commit()?;
        Ok(())
    }

    /// Remove o registro do anexo e devolve-o (o chamador apaga o arquivo).
    pub fn delete_attachment(&self, id: &str) -> Result<TaskAttachment> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let att = tx
            .query_row(
                "SELECT id,task_id,name,mime,size,path,created_at FROM task_attachments WHERE id=?1",
                [id],
                row_to_attachment,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("anexo {id}")))?;
        tx.execute("DELETE FROM task_attachments WHERE id=?1", [id])?;
        add_event(&tx, &att.task_id, "attachment_removed", &att.name)?;
        tx.execute(
            "UPDATE tasks SET updated_at=?2 WHERE id=?1",
            params![att.task_id, now_ms()],
        )?;
        tx.commit()?;
        Ok(att)
    }

    /// Tasks em `running` voltam para `queued`; registra evento `requeued`. Devolve quantas.
    /// (Também roda em `open`, antes de o daemon aceitar requisições.)
    pub fn requeue_running_tasks(&self) -> Result<usize> {
        requeue_running(&self.db())
    }

    /// Registra um evento no histórico da task (usado pela pipeline).
    pub fn add_task_event(&self, id: &str, kind: &str, message: &str) -> Result<()> {
        let db = self.db();
        ensure_task(&db, id)?;
        add_event(&db, id, kind, message)
    }

    /// Muda raia (se diferente) e status/erro da task. Ao trocar de raia, a task
    /// entra no fim da nova e a origem é renumerada. `error = None` limpa o erro.
    pub fn set_task_stage_status(
        &self,
        id: &str,
        stage: TaskStage,
        status: TaskStatus,
        error: Option<&str>,
    ) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let from_str: String = tx
            .query_row("SELECT stage FROM tasks WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("task {id}")))?;
        let from = TaskStage::parse(&from_str).unwrap_or(TaskStage::Backlog);
        let new_pos: Option<i64> = if from != stage {
            Some(tx.query_row(
                "SELECT COALESCE(MAX(queue_pos)+1,0) FROM tasks WHERE stage=?1",
                [stage.as_str()],
                |r| r.get(0),
            )?)
        } else {
            None
        };
        tx.execute(
            "UPDATE tasks SET stage=?2, status=?3, error=?4, updated_at=?5, queue_pos=COALESCE(?6, queue_pos)
             WHERE id=?1",
            params![id, stage.as_str(), status.as_str(), error, now_ms(), new_pos],
        )?;
        if from != stage {
            let src = lane_ids(&tx, from, None)?;
            renumber_lane(&tx, &src)?;
        }
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Grava branch e caminho da worktree da task.
    pub fn set_task_worktree(&self, id: &str, branch: &str, path: &str) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        ensure_task(&tx, id)?;
        tx.execute(
            "UPDATE tasks SET branch=?2, worktree_path=?3, updated_at=?4 WHERE id=?1",
            params![id, branch, path, now_ms()],
        )?;
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Vincula o PR encontrado pela branch, mantendo o histórico da task.
    pub fn set_task_pr(&self, id: &str, number: u64, url: &str, state: &str) -> Result<Task> {
        let number = i64::try_from(number)
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| CoreError::Invalid("número do PR inválido".into()))?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let cur = load_task(&tx, id)?;
        tx.execute(
            "UPDATE tasks SET pr_number=?2,pr_url=?3,pr_state=?4,updated_at=?5 WHERE id=?1",
            params![id, number, url, state, now_ms()],
        )?;
        if cur.pr_number != Some(number) || cur.pr_url.as_deref() != Some(url) {
            add_event(&tx, id, "pr_linked", &format!("PR #{number} vinculado"))?;
        }
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Aplica publicação/snapshot do PR sem deixar vínculo e transição parciais.
    pub fn apply_pr_snapshot(
        &self,
        id: &str,
        pr: &asaf_protocol::PrDetail,
        feedback: Option<&str>,
        publication_body: Option<&str>,
    ) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let cur = load_task(&tx, id)?;
        let mut stage = cur.stage;
        cache_pr_summary(&tx, id, pr)?;
        let mut status = cur.status;
        let mut error = cur.error.clone();
        if publication_body.is_some()
            && (stage != TaskStage::PullRequest || status != TaskStatus::Running)
        {
            return Err(CoreError::Invalid("publicação não está em execução".into()));
        }
        if let Some(body) = publication_body {
            insert_artifact(&tx, id, TaskStage::PullRequest, "pr_body", body, None)?;
            add_event(
                &tx,
                id,
                "pr_published",
                &format!("PR #{} publicado: {}", pr.number, pr.url),
            )?;
            status = TaskStatus::WaitingHuman;
            error = None;
        }
        if pr.state == "MERGED" && stage == TaskStage::PullRequest {
            stage = TaskStage::Done;
            status = TaskStatus::Idle;
            error = None;
            add_event(&tx, id, "pr_merged", &format!("PR #{} mesclado", pr.number))?;
        } else if pr.state == "CLOSED" && stage == TaskStage::PullRequest {
            status = TaskStatus::Blocked;
            error = Some("PR fechado sem merge; reabra-o antes de tentar novamente".into());
            if cur.status != TaskStatus::Blocked {
                add_event(&tx, id, "pr_closed", "PR fechado sem merge")?;
            }
        } else if let Some(feedback) =
            feedback.filter(|_| pr.state == "OPEN" && stage == TaskStage::PullRequest)
        {
            let prev:Option<String>=tx.query_row("SELECT content FROM task_artifacts WHERE task_id=?1 AND kind='pr_feedback' ORDER BY version DESC LIMIT 1",[id],|r|r.get(0)).optional()?;
            if prev.as_deref() != Some(feedback) {
                insert_artifact(
                    &tx,
                    id,
                    TaskStage::PullRequest,
                    "pr_feedback",
                    feedback,
                    None,
                )?;
                add_event(&tx, id, "pr_changes_required", feedback)?;
                stage = TaskStage::Implementing;
                status = TaskStatus::Queued;
                error = None;
            }
        }
        let number = i64::try_from(pr.number)
            .map_err(|_| CoreError::Invalid("número de PR inválido".into()))?;
        tx.execute("UPDATE tasks SET pr_number=?2,pr_url=?3,pr_state=?4,stage=?5,status=?6,error=?7,updated_at=?8,
            queue_pos=CASE WHEN stage<>?5 THEN (SELECT COALESCE(MAX(queue_pos),-1)+1 FROM tasks WHERE stage=?5) ELSE queue_pos END WHERE id=?1",
            params![id,number,pr.url,pr.state,stage.as_str(),status.as_str(),error,now_ms()])?;
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn record_pr_cleanup(&self, id: &str, path: &str, error: Option<&str>) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let cur = load_task(&tx, id)?;
        if cur.stage != TaskStage::Done
            || cur.pr_state.as_deref() != Some("MERGED")
            || cur.worktree_path.as_deref() != Some(path)
        {
            return Err(CoreError::Invalid(
                "task não está pronta para limpeza".into(),
            ));
        }
        if let Some(reason) = error {
            let prev:Option<String>=tx.query_row("SELECT message FROM task_events WHERE task_id=?1 AND kind='cleanup_skipped' ORDER BY created_at DESC,rowid DESC LIMIT 1",[id],|r|r.get(0)).optional()?;
            if prev.as_deref() != Some(reason) {
                add_event(&tx, id, "cleanup_skipped", reason)?;
            }
        } else {
            tx.execute(
                "UPDATE tasks SET worktree_path=NULL,updated_at=?2 WHERE id=?1",
                params![id, now_ms()],
            )?;
            add_event(
                &tx,
                id,
                "worktree_removed",
                "Worktree e branch local removidas após merge",
            )?;
        }
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Tasks com `status = queued`, na ordem do scheduler: prioridade
    /// (urgent > high > medium > low), `queue_pos`, `created_at`. A filtragem por
    /// etapa elegível (todo/research/planning) fica com o chamador.
    pub fn list_queued_tasks(&self) -> Result<Vec<Task>> {
        let db = self.db();
        let sql = format!(
            "SELECT {} FROM tasks WHERE status='queued'
             ORDER BY CASE priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END,
                      queue_pos, created_at, rowid",
            TASK_COLS
        );
        let mut st = db.prepare(&sql)?;
        let mut tasks: Vec<Task> = st
            .query_map([], row_to_task)?
            .collect::<std::result::Result<_, _>>()?;
        for t in &mut tasks {
            t.attachments = load_attachments(&db, &t.id)?;
        }
        Ok(tasks)
    }

    /// Grava um artefato de etapa ou feedback. A versão é
    /// `max + 1` por (task, kind), começando em 1.
    pub fn add_artifact(
        &self,
        task_id: &str,
        stage: TaskStage,
        kind: &str,
        content: &str,
        thread_id: Option<&str>,
    ) -> Result<TaskArtifact> {
        if !ARTIFACT_KINDS.contains(&kind) {
            return Err(CoreError::Invalid(format!(
                "tipo de artefato inválido: {kind}"
            )));
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        ensure_task(&tx, task_id)?;
        let art = insert_artifact(&tx, task_id, stage, kind, content, thread_id)?;
        tx.commit()?;
        Ok(art)
    }

    /// Conclusão de Implementação/Review: artefato, contador, eventos e estado
    /// são atômicos, inclusive se o daemon cair logo após a gravação.
    pub fn complete_development_stage(
        &self,
        task_id: &str,
        thread_id: &str,
        content: &str,
        review: Option<&ReviewResult>,
        max_review_attempts: u32,
    ) -> Result<Task> {
        if content.trim().is_empty() || max_review_attempts == 0 {
            return Err(CoreError::Invalid(
                "resultado vazio ou limite de review inválido".into(),
            ));
        }
        if let Some(r) = review {
            r.validate().map_err(|e| CoreError::Invalid(e.into()))?;
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        let cur = load_task(&tx, task_id)?;
        let expected = if review.is_some() {
            TaskStage::Review
        } else {
            TaskStage::Implementing
        };
        if cur.stage != expected || cur.status != TaskStatus::Running {
            return Err(CoreError::Invalid(
                "etapa de desenvolvimento não está em execução".into(),
            ));
        }
        let linked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1 AND task_id=?2 AND stage=?3)",
            params![thread_id, task_id, expected.as_str()],
            |r| r.get(0),
        )?;
        let duplicate: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_artifacts WHERE thread_id=?1)",
            [thread_id],
            |r| r.get(0),
        )?;
        if !linked || duplicate {
            return Err(CoreError::Invalid(
                "thread inválida ou resultado já aplicado".into(),
            ));
        }
        let kind = if review.is_some() {
            "review"
        } else {
            "implementation"
        };
        let art = insert_artifact(&tx, task_id, expected, kind, content, Some(thread_id))?;
        let mut attempts = cur.review_attempts;
        let (stage, status, error) = match review {
            None => (TaskStage::Review, TaskStatus::Running, None),
            Some(result) => {
                attempts += 1;
                match result.verdict {
                    ReviewVerdict::Approved => {
                        add_event(&tx, task_id, "review_approved", &result.summary)?;
                        (TaskStage::PullRequest, TaskStatus::Queued, None)
                    }
                    ReviewVerdict::ChangesRequested => {
                        add_event(&tx, task_id, "review_rejected", &result.summary)?;
                        if attempts >= i64::from(max_review_attempts) {
                            let reason = format!(
                                "Limite de {max_review_attempts} reviews atingido: {}",
                                result.summary
                            );
                            add_event(&tx, task_id, "review_blocked", &reason)?;
                            (TaskStage::Review, TaskStatus::Blocked, Some(reason))
                        } else {
                            (TaskStage::Implementing, TaskStatus::Running, None)
                        }
                    }
                }
            }
        };
        let new_pos: Option<i64> = if stage != cur.stage {
            Some(tx.query_row(
                "SELECT COALESCE(MAX(queue_pos),-1)+1 FROM tasks WHERE stage=?1",
                [stage.as_str()],
                |r| r.get(0),
            )?)
        } else {
            None
        };
        tx.execute(
            "UPDATE tasks SET stage=?2,status=?3,error=?4,review_attempts=?5,updated_at=?6,
             queue_pos=COALESCE(?7,queue_pos) WHERE id=?1",
            params![
                task_id,
                stage.as_str(),
                status.as_str(),
                error,
                attempts,
                now_ms(),
                new_pos
            ],
        )?;
        add_event(
            &tx,
            task_id,
            "stage_finished",
            &format!("Etapa {} concluída (v{})", expected.as_str(), art.version),
        )?;
        let task = load_task(&tx, task_id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Retry humano: erros repetem a etapa; review bloqueado reinicia o ciclo
    /// de correção, preservando todo o histórico e o feedback.
    pub fn retry_task(&self, id: &str) -> Result<Task> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let cur = load_task(&tx, id)?;
        if !matches!(cur.status, TaskStatus::Error | TaskStatus::Blocked) {
            return Err(CoreError::Invalid("task não está com erro".into()));
        }
        let restart = cur.stage == TaskStage::Review && cur.status == TaskStatus::Blocked;
        let stage = if restart {
            TaskStage::Implementing
        } else {
            cur.stage
        };
        let attempts = if restart { 0 } else { cur.review_attempts };
        let new_pos: Option<i64> = if restart {
            Some(tx.query_row(
                "SELECT COALESCE(MAX(queue_pos),-1)+1 FROM tasks WHERE stage=?1",
                [stage.as_str()],
                |r| r.get(0),
            )?)
        } else {
            None
        };
        tx.execute(
            "UPDATE tasks SET stage=?2,status='queued',error=NULL,review_attempts=?3,updated_at=?4,
             queue_pos=COALESCE(?5,queue_pos) WHERE id=?1",
            params![id, stage.as_str(), attempts, now_ms(), new_pos],
        )?;
        add_event(
            &tx,
            id,
            "retry",
            if restart {
                "ciclo de correção retomado pelo usuário"
            } else {
                "nova tentativa solicitada"
            },
        )?;
        let task = load_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    /// Todos os artefatos da task, em ordem de criação.
    pub fn list_artifacts(&self, task_id: &str) -> Result<Vec<TaskArtifact>> {
        let db = self.db();
        let sql = format!(
            "SELECT {ARTIFACT_COLS} FROM task_artifacts WHERE task_id=?1 ORDER BY created_at, rowid"
        );
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map([task_id], row_to_artifact)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Artefato de maior versão do tipo `kind`, se existir.
    pub fn latest_artifact(&self, task_id: &str, kind: &str) -> Result<Option<TaskArtifact>> {
        let sql = format!(
            "SELECT {ARTIFACT_COLS} FROM task_artifacts WHERE task_id=?1 AND kind=?2 ORDER BY version DESC LIMIT 1"
        );
        Ok(self
            .db()
            .query_row(&sql, params![task_id, kind], row_to_artifact)
            .optional()?)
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

    /// Mantém o total global e o vínculo por thread na mesma transação.
    pub fn record_thread_usage(
        &self,
        thread_id: &str,
        agent: AgentKind,
        input: u64,
        output: u64,
        cost: Option<f64>,
    ) -> Result<()> {
        if cost.is_some_and(|c| !c.is_finite() || c < 0.0) {
            return Err(CoreError::Invalid("custo inválido".into()));
        }
        let input =
            i64::try_from(input).map_err(|_| CoreError::Invalid("tokens inválidos".into()))?;
        let output =
            i64::try_from(output).map_err(|_| CoreError::Invalid("tokens inválidos".into()))?;
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("INSERT INTO thread_usage(thread_id,input_tokens,output_tokens,cost_usd,reports,cost_reports) VALUES (?1,?2,?3,?4,1,?5)
            ON CONFLICT(thread_id) DO UPDATE SET input_tokens=input_tokens+?2,output_tokens=output_tokens+?3,cost_usd=cost_usd+?4,reports=reports+1,cost_reports=cost_reports+?5",
            params![thread_id,input,output,cost.unwrap_or(0.0),i64::from(cost.is_some())])?;
        tx.execute("INSERT INTO usage(agent,input_tokens,output_tokens,cost_usd,turns) VALUES (?1,?2,?3,?4,1)
            ON CONFLICT(agent) DO UPDATE SET input_tokens=input_tokens+?2,output_tokens=output_tokens+?3,cost_usd=cost_usd+?4,turns=turns+1",
            params![agent.as_str(),input,output,cost.unwrap_or(0.0)])?;
        tx.execute("UPDATE tasks SET updated_at=MAX(updated_at+1,?2) WHERE id=(SELECT task_id FROM threads WHERE id=?1)",params![thread_id,now_ms()])?;
        tx.commit()?;
        Ok(())
    }

    pub fn task_usage_by_stage(&self, id: &str) -> Result<Vec<asaf_protocol::TaskStageUsage>> {
        let db = self.db();
        ensure_task(&db, id)?;
        let mut query = db.prepare(
            "SELECT DISTINCT stage,agent FROM threads WHERE task_id=?1 ORDER BY stage,agent",
        )?;
        let rows = query
            .query_map([id], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(stage, agent)| {
                let usage = usage_for(&db, id, stage.as_deref(), Some(&agent))?;
                let parsed = AgentKind::parse(&agent)
                    .ok_or_else(|| CoreError::Invalid("agente desconhecido".into()))?;
                Ok(asaf_protocol::TaskStageUsage {
                    stage: stage.as_deref().and_then(TaskStage::parse),
                    agent: parsed,
                    usage,
                })
            })
            .collect()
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
        if s.pipeline.max_concurrent < 1 {
            return Err(CoreError::Invalid(
                "pipeline.max_concurrent deve ser pelo menos 1".into(),
            ));
        }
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
            pipeline_config: None,
        };
        let p = s
            .add_project_with("/tmp/meta", Some("  Meu App "), meta)
            .unwrap();
        assert_eq!(p.name, "Meu App");
        assert_eq!(s.get_project(&p.id).unwrap(), p);
        assert_eq!(
            s.get_project(&p.id).unwrap().default_agent,
            Some(AgentKind::Codex)
        );
        let bad = ProjectMeta {
            color: Some("blue".into()),
            ..Default::default()
        };
        assert!(matches!(
            s.add_project_with("/tmp/x", None, bad),
            Err(CoreError::Invalid(_))
        ));
        // nome em branco cai no nome da pasta
        assert_eq!(
            s.add_project_with("/tmp/pasta", Some(" "), ProjectMeta::default())
                .unwrap()
                .name,
            "pasta"
        );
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

    fn new_task(p: &Project, title: &str, priority: TaskPriority, stage: TaskStage) -> NewTask {
        NewTask {
            project_id: p.id.clone(),
            title: title.into(),
            description: String::new(),
            base_branch: "main".into(),
            priority,
            stage,
        }
    }

    #[test]
    fn settings_legacy_json_loads_and_max_concurrent_is_validated() {
        let s = Store::in_memory().unwrap();
        s.db()
            .execute(
                "INSERT INTO settings(key,value) VALUES ('app', ?1)",
                [r#"{"default_agent":"gemini","theme":"dark","worktree_root":"../wt"}"#],
            )
            .unwrap();
        let st = s.settings().unwrap();
        assert_eq!(st.default_agent, AgentKind::Gemini);
        assert_eq!(st.pipeline, asaf_protocol::PipelineSettings::default());

        let mut bad = st.clone();
        bad.pipeline.max_concurrent = 0;
        assert!(matches!(s.save_settings(&bad), Err(CoreError::Invalid(_))));
        // rejeitado = nada gravado
        assert_eq!(s.settings().unwrap().pipeline.max_concurrent, 2);

        let mut ok = st;
        ok.pipeline.max_concurrent = 1;
        ok.pipeline.stages.insert(
            asaf_protocol::PipelineStage::Review,
            asaf_protocol::StageConfig {
                effort: Some(asaf_protocol::Effort::Low),
                ..Default::default()
            },
        );
        s.save_settings(&ok).unwrap();
        assert_eq!(s.settings().unwrap(), ok);
    }

    #[test]
    fn project_pipeline_config_persists_on_add() {
        let s = Store::in_memory().unwrap();
        let mut cfg = StageConfigs::new();
        cfg.insert(
            asaf_protocol::PipelineStage::Planning,
            asaf_protocol::StageConfig {
                model: Some("sonnet".into()),
                ..Default::default()
            },
        );
        let meta = ProjectMeta {
            pipeline_config: Some(cfg.clone()),
            ..Default::default()
        };
        let p = s.add_project_with("/tmp/pc", None, meta).unwrap();
        assert_eq!(s.get_project(&p.id).unwrap().pipeline_config, Some(cfg));
        let plain = s.add_project("/tmp/pc2", None).unwrap();
        assert_eq!(s.get_project(&plain.id).unwrap().pipeline_config, None);
        assert_eq!(s.list_projects().unwrap().len(), 2);
    }

    #[test]
    fn task_threads_are_hidden_from_list_threads() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/tt", None).unwrap();
        let task = s
            .create_task(new_task(&p, "T", TaskPriority::Medium, TaskStage::Todo))
            .unwrap();
        let free = s
            .create_thread(&p.id, "/tmp/tt", AgentKind::Claude, Some("livre"))
            .unwrap();
        let tt = s
            .create_task_thread(
                &p.id,
                &task.id,
                TaskStage::Research,
                "/tmp/tt",
                AgentKind::Codex,
                Some("#1 Pesquisa"),
            )
            .unwrap();
        assert_eq!(tt.task_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(tt.stage, Some(TaskStage::Research));
        assert_eq!(free.task_id, None);

        assert_eq!(s.list_threads(&p.id, None).unwrap(), vec![free.clone()]);
        assert_eq!(s.list_threads(&p.id, Some("/tmp/tt")).unwrap(), vec![free]);
        assert_eq!(
            s.get_thread(&tt.id).unwrap(),
            tt,
            "get_thread ainda enxerga a thread de task"
        );

        let refs = s.list_task_threads(&task.id).unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(
            (refs[0].id.as_str(), refs[0].stage, refs[0].agent),
            (tt.id.as_str(), TaskStage::Research, AgentKind::Codex)
        );
        assert!(s.list_task_threads("nao-existe").unwrap().is_empty());
        assert!(s
            .create_task_thread(
                &p.id,
                "nao-existe",
                TaskStage::Research,
                "/tmp/tt",
                AgentKind::Claude,
                None
            )
            .is_err());
    }

    #[test]
    fn legacy_threads_table_gets_task_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL);
             CREATE TABLE threads (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, worktree_path TEXT NOT NULL, agent TEXT NOT NULL, title TEXT NOT NULL, agent_session_id TEXT, state TEXT NOT NULL, created_at INTEGER NOT NULL);
             INSERT INTO projects VALUES ('p','velho','/tmp/v',1);
             INSERT INTO threads VALUES ('t','p','/tmp/v','claude','antiga',NULL,'running',1);",
        )
        .unwrap();
        let s = Store::init(conn).unwrap();
        let t = s.get_thread("t").unwrap();
        assert_eq!(
            (t.state, t.task_id, t.stage),
            (ThreadState::Idle, None, None)
        );
        assert_eq!(s.list_threads("p", None).unwrap().len(), 1);
        assert_eq!(s.get_project("p").unwrap().pipeline_config, None);
    }

    #[test]
    fn development_completion_rolls_back_on_failure_and_survives_restart_without_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("asaf.db");
        let (id, thread_id) = {
            let s = Store::open(&db).unwrap();
            let p = s.add_project("/tmp/development", None).unwrap();
            let t = s
                .create_task(new_task(
                    &p,
                    "Review",
                    TaskPriority::Medium,
                    TaskStage::Backlog,
                ))
                .unwrap();
            let th = s
                .create_task_thread(
                    &p.id,
                    &t.id,
                    TaskStage::Review,
                    "/tmp/wt",
                    AgentKind::Claude,
                    None,
                )
                .unwrap();
            s.set_task_stage_status(&t.id, TaskStage::Review, TaskStatus::Running, None)
                .unwrap();
            let result = ReviewResult {
                verdict: ReviewVerdict::Approved,
                summary: "Validado".into(),
                findings: vec![],
            };
            let before_events = s.task_events(&t.id).unwrap();
            s.db().execute_batch("CREATE TRIGGER fail_completion AFTER UPDATE OF stage ON tasks WHEN NEW.stage='pull_request'
                BEGIN SELECT RAISE(ABORT, 'simular falha na transação'); END;").unwrap();
            assert!(s
                .complete_development_stage(&t.id, &th.id, "resultado", Some(&result), 3)
                .is_err());
            let unchanged = s.get_task(&t.id).unwrap();
            assert_eq!(
                (unchanged.stage, unchanged.status, unchanged.review_attempts),
                (TaskStage::Review, TaskStatus::Running, 0)
            );
            assert!(s.list_artifacts(&t.id).unwrap().is_empty());
            assert_eq!(s.task_events(&t.id).unwrap(), before_events);
            s.db()
                .execute_batch("DROP TRIGGER fail_completion")
                .unwrap();
            s.complete_development_stage(&t.id, &th.id, "resultado", Some(&result), 3)
                .unwrap();
            (t.id, th.id)
        };
        let s = Store::open(&db).unwrap();
        let t = s.get_task(&id).unwrap();
        assert_eq!(
            (t.stage, t.status, t.review_attempts),
            (TaskStage::PullRequest, TaskStatus::Queued, 1)
        );
        // Uma repetição tardia não aplica o mesmo veredito duas vezes.
        let result = ReviewResult {
            verdict: ReviewVerdict::Approved,
            summary: "Validado".into(),
            findings: vec![],
        };
        assert!(s
            .complete_development_stage(&id, &thread_id, "resultado", Some(&result), 3)
            .is_err());
        assert_eq!(s.list_artifacts(&id).unwrap().len(), 1);
        assert_eq!(s.get_task(&id).unwrap().review_attempts, 1);
    }

    #[test]
    fn development_completion_rejects_unrelated_threads_and_invalid_reviews() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/invalid-review", None).unwrap();
        let t = s
            .create_task(new_task(
                &p,
                "Review",
                TaskPriority::Medium,
                TaskStage::Backlog,
            ))
            .unwrap();
        let other = s
            .create_task(new_task(
                &p,
                "Outra",
                TaskPriority::Medium,
                TaskStage::Backlog,
            ))
            .unwrap();
        let unrelated = s
            .create_task_thread(
                &p.id,
                &other.id,
                TaskStage::Review,
                "/tmp/wt2",
                AgentKind::Claude,
                None,
            )
            .unwrap();
        s.set_task_stage_status(&t.id, TaskStage::Review, TaskStatus::Running, None)
            .unwrap();
        let mut result = ReviewResult {
            verdict: ReviewVerdict::Approved,
            summary: "OK".into(),
            findings: vec![],
        };
        assert!(s
            .complete_development_stage(&t.id, &unrelated.id, "texto", Some(&result), 3)
            .is_err());
        let th = s
            .create_task_thread(
                &p.id,
                &t.id,
                TaskStage::Review,
                "/tmp/wt",
                AgentKind::Claude,
                None,
            )
            .unwrap();
        result.verdict = ReviewVerdict::ChangesRequested;
        assert!(s
            .complete_development_stage(&t.id, &th.id, "texto", Some(&result), 3)
            .is_err());
        assert!(s.list_artifacts(&t.id).unwrap().is_empty());
        assert_eq!(s.get_task(&t.id).unwrap().review_attempts, 0);
    }

    #[test]
    fn thread_usage_keeps_unknown_cost_and_survives_restart_without_mixing_agents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.db");
        let id = {
            let s = Store::open(&path).unwrap();
            let p = s.add_project("/tmp/usage", None).unwrap();
            let t = s
                .create_task(new_task(
                    &p,
                    "Uso",
                    TaskPriority::Medium,
                    TaskStage::Backlog,
                ))
                .unwrap();
            let a = s
                .create_task_thread(
                    &p.id,
                    &t.id,
                    TaskStage::Research,
                    "/tmp/wt",
                    AgentKind::Claude,
                    None,
                )
                .unwrap();
            let b = s
                .create_task_thread(
                    &p.id,
                    &t.id,
                    TaskStage::Implementing,
                    "/tmp/wt",
                    AgentKind::Codex,
                    None,
                )
                .unwrap();
            let stamp = s.get_task(&t.id).unwrap().updated_at;
            s.record_thread_usage(&a.id, AgentKind::Claude, 100, 20, None)
                .unwrap();
            assert!(s.get_task(&t.id).unwrap().updated_at > stamp);
            assert_eq!(s.get_task(&t.id).unwrap().usage.cost_usd, None);
            s.record_thread_usage(&b.id, AgentKind::Codex, 200, 30, Some(0.04))
                .unwrap();
            let usage = s.get_task(&t.id).unwrap().usage;
            assert_eq!(
                (
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.reports,
                    usage.cost_reports
                ),
                (300, 50, 2, 1)
            );
            assert_eq!(usage.cost_usd, Some(0.04));
            let before = s.usage(AgentKind::Claude).unwrap();
            assert!(s
                .record_thread_usage("unknown", AgentKind::Claude, 9, 9, Some(1.0))
                .is_err());
            assert_eq!(s.usage(AgentKind::Claude).unwrap(), before);
            assert!(s
                .record_thread_usage(&a.id, AgentKind::Claude, 9, 9, Some(-1.0))
                .is_err());
            t.id
        };
        let s = Store::open(&path).unwrap();
        let usage = s.get_task(&id).unwrap().usage;
        assert_eq!(usage.cost_usd, Some(0.04));
        assert_eq!(usage.cost_reports, 1);
        let stages = s.task_usage_by_stage(&id).unwrap();
        assert_eq!(stages.len(), 2);
        assert!(stages
            .iter()
            .any(|u| u.agent == AgentKind::Claude && u.usage.cost_usd.is_none()));
    }

    #[test]
    fn artifacts_are_versioned_per_kind() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/art", None).unwrap();
        let t = s
            .create_task(new_task(&p, "A", TaskPriority::Low, TaskStage::Todo))
            .unwrap();
        let r1 = s
            .add_artifact(
                &t.id,
                TaskStage::Research,
                "research",
                "pesquisa",
                Some("th1"),
            )
            .unwrap();
        let p1 = s
            .add_artifact(&t.id, TaskStage::Planning, "plan", "plano 1", None)
            .unwrap();
        let p2 = s
            .add_artifact(&t.id, TaskStage::Planning, "plan", "plano 2", None)
            .unwrap();
        let fb = s
            .add_artifact(&t.id, TaskStage::Planning, "feedback", "ajusta X", None)
            .unwrap();
        assert_eq!(
            (r1.version, p1.version, p2.version, fb.version),
            (1, 1, 2, 1)
        );
        assert_eq!(r1.thread_id.as_deref(), Some("th1"));
        assert_eq!(r1.stage, TaskStage::Research);

        assert_eq!(s.list_artifacts(&t.id).unwrap().len(), 4);
        assert_eq!(s.latest_artifact(&t.id, "plan").unwrap(), Some(p2));
        assert_eq!(s.latest_artifact(&t.id, "research").unwrap(), Some(r1));
        assert_eq!(s.latest_artifact(&t.id, "nope").unwrap_or(None), None);
        assert!(matches!(
            s.add_artifact(&t.id, TaskStage::Research, "outro", "x", None),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            s.add_artifact("nao-existe", TaskStage::Research, "plan", "x", None),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn queued_tasks_follow_priority_then_queue_pos() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/q", None).unwrap();
        let low = s
            .create_task(new_task(&p, "low", TaskPriority::Low, TaskStage::Todo))
            .unwrap();
        let med1 = s
            .create_task(new_task(&p, "med1", TaskPriority::Medium, TaskStage::Todo))
            .unwrap();
        let urg = s
            .create_task(new_task(&p, "urg", TaskPriority::Urgent, TaskStage::Todo))
            .unwrap();
        let high = s
            .create_task(new_task(&p, "high", TaskPriority::High, TaskStage::Todo))
            .unwrap();
        let med2 = s
            .create_task(new_task(&p, "med2", TaskPriority::Medium, TaskStage::Todo))
            .unwrap();
        // backlog não entra na fila
        s.create_task(new_task(&p, "bl", TaskPriority::Urgent, TaskStage::Backlog))
            .unwrap();
        let titles: Vec<String> = s
            .list_queued_tasks()
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(titles, ["urg", "high", "med1", "med2", "low"]);
        let _ = (low, med1, urg, high, med2);
    }

    #[test]
    fn stage_status_worktree_and_events() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("/tmp/st", None).unwrap();
        let a = s
            .create_task(new_task(&p, "A", TaskPriority::Medium, TaskStage::Todo))
            .unwrap();
        let b = s
            .create_task(new_task(&p, "B", TaskPriority::Medium, TaskStage::Todo))
            .unwrap();

        let w = s
            .set_task_worktree(&a.id, "asaf/task-1-a", "/tmp/wt/a")
            .unwrap();
        assert_eq!(
            (w.branch.as_deref(), w.worktree_path.as_deref()),
            (Some("asaf/task-1-a"), Some("/tmp/wt/a"))
        );

        // troca de raia: entra no fim da nova e a origem é renumerada
        let r = s
            .set_task_stage_status(&a.id, TaskStage::Research, TaskStatus::Running, None)
            .unwrap();
        assert_eq!(
            (r.stage, r.status, r.queue_pos),
            (TaskStage::Research, TaskStatus::Running, 0)
        );
        let todo_left = s.list_tasks(Some(&p.id)).unwrap();
        let b_now = todo_left.iter().find(|t| t.id == b.id).unwrap();
        assert_eq!(b_now.queue_pos, 0, "origem renumerada");

        // mesma raia: queue_pos preservado; erro gravado e limpo depois
        let e = s
            .set_task_stage_status(
                &a.id,
                TaskStage::Research,
                TaskStatus::Error,
                Some("falhou"),
            )
            .unwrap();
        assert_eq!(
            (e.status, e.error.as_deref(), e.queue_pos),
            (TaskStatus::Error, Some("falhou"), 0)
        );
        let ok = s
            .set_task_stage_status(&a.id, TaskStage::Research, TaskStatus::Queued, None)
            .unwrap();
        assert_eq!(ok.error, None);
        assert!(s
            .set_task_stage_status("nao-existe", TaskStage::Research, TaskStatus::Idle, None)
            .is_err());

        s.add_task_event(&a.id, "stage_started", "pesquisa")
            .unwrap();
        assert!(s.add_task_event("nao-existe", "x", "y").is_err());
        // set_task_stage_status / set_task_worktree não gravam evento; quem chama decide
        let kinds: Vec<String> = s
            .task_events(&a.id)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds, ["created", "stage_started"]);
    }

    #[test]
    fn running_tasks_are_requeued_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("q.db");
        let id = {
            let s = Store::open(&db).unwrap();
            let p = s.add_project("/tmp/rq", None).unwrap();
            let t = s
                .create_task(new_task(&p, "R", TaskPriority::High, TaskStage::Todo))
                .unwrap();
            s.set_task_stage_status(&t.id, TaskStage::Research, TaskStatus::Running, None)
                .unwrap();
            t.id
        };
        let s = Store::open(&db).unwrap();
        let t = s.get_task(&id).unwrap();
        assert_eq!(
            (t.stage, t.status),
            (TaskStage::Research, TaskStatus::Queued)
        );
        let kinds: Vec<String> = s
            .task_events(&id)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds.last().map(String::as_str), Some("requeued"));
        assert_eq!(s.requeue_running_tasks().unwrap(), 0);
    }
}
