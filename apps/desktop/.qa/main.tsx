import { createRoot } from "react-dom/client";
import App from "../src/App";
import { ApiProvider } from "../src/lib/api";
import { mockApi } from "../src/test/mockApi";
import "@fontsource-variable/inter";
import "../src/styles.css";

const now = Date.now();
const projects = [
  { id: "p1", name: "apex", path: "/repo/apex", created_at: now, color: "#22c55e" },
  { id: "p2", name: "sdr-agent", path: "/repo/sdr", created_at: now, color: "#a855f7" },
];
let tasks: any[] = [
  ["Kanban com raias da pipeline", "backlog", "medium", 1],
  ["Corrigir limite semanal do Claude", "todo", "urgent", 2],
  ["Integração com GitHub PRs", "research", "high", 3],
  ["Refatorar store de settings", "planning", "low", 4],
  ["Tema claro no editor", "awaiting_approval", "medium", 5],
  ["Fila com concorrência", "implementing", "high", 6],
  ["Anexos nas tasks", "review", "medium", 7],
  ["Dark mode no terminal", "pull_request", "medium", 8],
  ["Sidebar em seções", "done", "low", 9],
].map(([title, stage, priority, n], i) => ({
  id: "t" + n, number: n, project_id: i % 3 === 1 ? "p2" : "p1", title, description: "Descrição da task " + n,
  base_branch: "main", priority, stage, status: stage === "todo" ? "queued" : ["research","planning","implementing","review"].includes(stage as string) ? "running" : stage === "awaiting_approval" ? "waiting_human" : "idle",
  queue_pos: 0, branch: null, worktree_path: null, agent_config: null, review_attempts: 0,
  pr_number: null, pr_url: null, pr_state: null, error: null, created_at: now, updated_at: now,
  attachments: n === 3 ? [{ id: "a1", task_id: "t3", name: "mock.png", mime: "image/png", size: 1200, path: "/x", created_at: now }] : [],
}));
const h: Record<string, (p: any) => unknown> = {
  "app.ping": () => ({ protocol: 7 }),
  "project.list": () => projects,
  "worktree.list": () => [],
  "thread.list": () => [],
  "settings.get": () => ({ default_agent: "claude", theme: "dark", worktree_root: "../.apex-worktrees", pipeline: { max_concurrent: 2, max_review_attempts: 3, stages: {} } }),
  "agent.status": () => [], "agent.limits": () => [], "agent.updates": () => [], "agent.usage_history": () => [],
  "git.branches": () => ["main", "develop", "feat/x"],
  "task.list": () => tasks,
  "task.get": ({ id }: any) => ({ task: tasks.find((t) => t.id === id), events: [{ id: "e1", task_id: id, kind: "created", message: "Task criada", created_at: now }],
    artifacts: [
      { id: "r1", task_id: id, stage: "research", kind: "research", version: 1, content: "## Pesquisa\n\n- `apps/desktop/src/styles.css` define as variáveis de tema\n- O editor usa `editorTheme.ts`\n\n**Riscos:** contraste baixo no modo claro.", thread_id: "th1", created_at: now - 3000 },
      { id: "p1", task_id: id, stage: "planning", kind: "plan", version: 1, content: "## Plano v1\n\n1. Criar tema claro\n2. Testar", thread_id: "th2", created_at: now - 2000 },
      { id: "f1", task_id: id, stage: "planning", kind: "feedback", version: 1, content: "Incluir testes visuais", thread_id: null, created_at: now - 1500 },
      { id: "p2", task_id: id, stage: "planning", kind: "plan", version: 2, content: "## Plano v2\n\n### Entendimento\nAdicionar tema claro ao editor.\n\n### Etapas\n1. Mapear tokens em `editorTheme.ts`\n2. Ligar ao `data-theme`\n3. Testes visuais\n\n### Critérios de aceite\n- Contraste AA", thread_id: "th3", created_at: now - 1000 },
    ],
    threads: [
      { id: "th1", stage: "research", state: "idle", agent: "claude", created_at: now - 3000 },
      { id: "th2", stage: "planning", state: "idle", agent: "claude", created_at: now - 2000 },
      { id: "th3", stage: "planning", state: "idle", agent: "codex", created_at: now - 1000 },
    ] }),
  "thread.messages": () => [{ id: "m1", thread_id: "th1", role: "user", content: "Pesquise...", created_at: now }, { id: "m2", thread_id: "th1", role: "tool", content: "Read: styles.css", created_at: now }, { id: "m3", thread_id: "th1", role: "assistant", content: "Encontrei as variáveis de tema.", created_at: now }],
  "task.move": ({ id, stage }: any) => { const t = tasks.find((x) => x.id === id); t.stage = stage; return t; },
  "task.create": (p: any) => { const t = { ...tasks[0], ...p, id: "n" + Date.now(), number: tasks.length + 1, attachments: [] }; tasks = [...tasks, t]; return t; },
  "pipeline.status": () => ({ max_concurrent: 2, running: 3, queued: 1, active: [] }),
};
const { api } = mockApi(new Proxy(h, { get: (o, k: string) => o[k] ?? (() => null) }));
localStorage.setItem("apex.view", "tasks");
createRoot(document.getElementById("root")!).render(<ApiProvider api={api}><App /></ApiProvider>);
