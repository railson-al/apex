/// Never put a key, token or credential in a message.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("git: {message}")]
    Git { message: String },
    /// Only `apex/` branches are pushed, never the default branch.
    #[error("push refused: {0}")]
    PushRefused(String),
    #[error("gh: {message}")]
    Gh { message: String },
    #[error("program not found: {0}")]
    ProgramNotFound(String),
    /// What was not found: "project", "thread", "home directory"...
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("agent: {0}")]
    Agent(String),
    #[error("keychain: {0}")]
    Keychain(String),
    /// The project was not trusted by the user, so no agent may start in it.
    #[error("project is not trusted")]
    NotTrusted,
    /// The feature has no implementation on this operating system yet.
    #[error("not supported on this operating system: {0}")]
    Unsupported(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;
