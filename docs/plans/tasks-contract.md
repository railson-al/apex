# Contrato RPC — Tasks (Fase 1)

Fonte única para backend (Rust) e frontend (TS). JSON em snake_case, timestamps `i64` em ms (`now_ms()`), ids `String` (uuid v4, como projetos/threads).
`PROTOCOL_VERSION` passa de 5 para **6** nos dois lados.

## Tipos

```ts
type TaskStage = "backlog" | "todo" | "research" | "planning" | "awaiting_approval"
               | "implementing" | "review" | "pull_request" | "done" | "canceled";
type TaskStatus = "idle" | "queued" | "running" | "waiting_human" | "blocked" | "error";
type TaskPriority = "low" | "medium" | "high" | "urgent";

interface TaskAttachment { id: string; task_id: string; name: string; mime: string; size: number; path: string; created_at: number }

interface Task {
  id: string;
  number: number;              // sequencial por projeto (1, 2, 3...) — usado em "task-<n>"
  project_id: string;
  title: string;
  description: string;         // markdown
  base_branch: string;
  priority: TaskPriority;
  stage: TaskStage;
  status: TaskStatus;          // Fase 1: "idle" (ou "queued" quando stage = "todo")
  queue_pos: number;           // ordem dentro da raia (menor = primeiro)
  branch: string | null;
  worktree_path: string | null;
  agent_config: unknown | null; // JSON livre (usado na Fase 2/5)
  review_attempts: number;
  pr_number: number | null;
  pr_url: string | null;
  pr_state: string | null;
  error: string | null;
  created_at: number;
  updated_at: number;
  attachments: TaskAttachment[];
}

interface TaskEvent { id: string; task_id: string; kind: string; message: string; created_at: number }
```

Rust: enums com `#[serde(rename_all = "snake_case")]`; `Task`, `TaskAttachment`, `TaskEvent` em `apex-protocol`.

## Métodos

| Método | Params | Resultado | Notas |
|---|---|---|---|
| `task.list` | `{ project_id?: string }` | `Task[]` | ordenado por `queue_pos`, depois `created_at` |
| `task.get` | `{ id }` | `{ task: Task, events: TaskEvent[] }` | eventos em ordem cronológica |
| `task.create` | `{ project_id, title, description?, base_branch?, priority?, stage? }` | `Task` | título obrigatório (trim, não vazio); projeto precisa existir; `base_branch` padrão = branch atual do repo do projeto; `priority` padrão `medium`; `stage` só `backlog` (padrão) ou `todo`; `queue_pos` = fim da raia; registra evento `created` |
| `task.update` | `{ id, title?, description?, base_branch?, priority?, agent_config? }` | `Task` | atualiza `updated_at`; evento `updated` |
| `task.move` | `{ id, stage, before_id? }` | `Task` | muda raia e reordena (insere antes de `before_id`, senão no fim); recalcula `queue_pos` da raia; evento `moved` com "de → para" |
| `task.delete` | `{ id }` | `null` | apaga anexos do disco também |
| `task.attach` | `{ task_id, source_path }` | `TaskAttachment` | daemon copia o arquivo para `<data_dir>/attachments/<task_id>/<attachment_id>-<nome>`; máx. 25 MiB; mime pela extensão; evento `attachment_added` |
| `task.detach` | `{ id }` | `null` | remove arquivo e registro |
| `git.branches` | `{ root }` | `string[]` | branches locais + remotas (`origin/x` vira `x`, sem duplicar, sem `HEAD`); a atual primeiro; `root` passa por `known_root` |

## Notificações

| Evento | Payload |
|---|---|
| `task.updated` | `{ task: Task }` — emitido em create/update/move/attach/detach |
| `task.deleted` | `{ id }` |

## Persistência (apex-core)

```sql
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
```
