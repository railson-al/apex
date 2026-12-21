-- Real columns hold what is filtered or ordered; `data` holds the rest as JSON.

CREATE TABLE projects (
    id   TEXT PRIMARY KEY,
    data TEXT NOT NULL
);

CREATE TABLE accounts (
    id         TEXT PRIMARY KEY,
    -- Never inside `data`: the public Account has no folder.
    config_dir TEXT NOT NULL,
    data       TEXT NOT NULL
);

CREATE TABLE threads (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    status     TEXT NOT NULL,
    stage      TEXT,
    position   REAL NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    -- An agent process of this thread was alive when the app last wrote.
    running    INTEGER NOT NULL DEFAULT 0,
    -- Provider session ids and stage outputs, not part of model::Thread.
    internal   TEXT NOT NULL DEFAULT '{}',
    data       TEXT NOT NULL
);
CREATE INDEX threads_project ON threads(project_id);
CREATE INDEX threads_status ON threads(status, updated_at);

CREATE TABLE items (
    id         TEXT PRIMARY KEY,
    thread_id  TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    -- ItemBody as JSON.
    data       TEXT NOT NULL,
    UNIQUE (thread_id, seq)
);

CREATE TABLE settings (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    data TEXT NOT NULL
);

-- scope is '' for the default rules, else a project id.
CREATE TABLE boards (
    scope TEXT PRIMARY KEY,
    data  TEXT NOT NULL
);
