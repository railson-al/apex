// Página de inspeção visual com dados falsos: http://localhost:1420/.qa/index.html
//   ?view=home|tasks  ?theme=light|dark  ?win=1 (botões da janela)
//   ?do=Configurações|Aparência   clica, em ordem, nos elementos com esse nome ou texto
import { createRoot } from "react-dom/client";
import "@fontsource-variable/inter";
import "../src/styles.css";
import App from "../src/App";
import { ApiProvider } from "../src/lib/api";
import { PROTOCOL_VERSION } from "../src/lib/protocol";
import { mockApi } from "../src/test/mockApi";

const query = new URLSearchParams(location.search);
// ?win=1 finge o Tauri, para ver os botões da janela
if (query.has("win")) Object.assign(window, { __TAURI_INTERNALS__: {
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
  invoke: async (cmd: string) => (cmd.includes("is_maximized") ? false : 0), transformCallback: () => 0,
} });
const now = Date.now();
const projects = [
  { id: "p1", name: "apex", path: "/repo/apex", created_at: now, color: "#2783de", icon: "rocket" },
  { id: "p2", name: "sdr-agent", path: "/repo/sdr", created_at: now, color: "#b577d6" },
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
const threads = [
  ["c1", "Tema claro no editor", "claude", "idle"], ["c2", "Revisar contraste", "codex", "running"], ["c3", "Migração do banco", "opencode", "idle"],
].map(([id, title, agent, state]) => ({ id, project_id: "p1", worktree_path: "/repo/apex-tema", agent, title, agent_session_id: null, state, created_at: now }));
const conversation = [
  ["user", "Adapte o tema do editor para acompanhar o modo claro. Os tokens estão em `styles.css`."],
  ["tool", "Read: apps/desktop/src/lib/editorTheme.ts"], ["tool", "Bash: npm test"],
  ["assistant", "O editor agora lê as mesmas variáveis do resto da interface.\n\n## O que mudou\n\n1. As cores de realce saíram de valores fixos e viraram **tokens por tema**.\n2. O contraste dos comentários subiu para 4,9:1 no claro.\n\n```ts\nconst c = { bg: \"var(--bg-base)\", text: \"var(--content-primary)\" };\n```\n\nFalta decidir se o terminal também deve acompanhar o tema. Veja [a discussão](https://example.com) antes de seguir."],
  ["user", "Pode seguir com o terminal."],
].map(([role, content], i) => ({ id: `m${i}`, thread_id: "c1", role, content, created_at: now }));
const h: Record<string, (p: any) => unknown> = {
  "app.ping": () => ({ protocol: PROTOCOL_VERSION }),
  "project.list": () => projects,
  "worktree.list": ({ project_id }: any) => {
    const path = projects.find((p) => p.id === project_id)!.path;
    return [
      { path, branch: "main", head: null, is_main: true, locked: false },
      { path: `${path}-tema`, branch: "feat/tema-claro", head: null, is_main: false, locked: false },
    ];
  },
  "thread.list": ({ project_id, worktree_path }: any) => threads.filter((t) => t.project_id === project_id && (!worktree_path || t.worktree_path === worktree_path)),
  "settings.get": () => ({ default_agent: "claude", theme: query.get("theme") ?? "dark", worktree_root: "../.apex-worktrees", pipeline: { max_concurrent: 2, max_review_attempts: 3, stages: {} } }),
  "agent.status": () => ["claude", "codex"].map((agent) => ({ agent, installed: true, binary_path: `/usr/bin/${agent}`, version: "1", logged_in: true, usage: { input_tokens: 0, output_tokens: 0, cost_usd: 0, turns: 0 } })),
  "agent.limits": () => [["claude", "max", 42, 71], ["codex", "plus", 12, 93]].map(([agent, plan, five, week]) => ({
    agent, plan, updated_at: now / 1000, error: null,
    five_hour: { used_percent: five, window_minutes: 300, resets_at: now / 1000 + 7200 }, weekly: { used_percent: week, window_minutes: 10080, resets_at: now / 1000 + 200000 },
  })),
  "agent.updates": () => [["claude", true], ["codex", false]].map(([agent, update_available]) => ({ agent, installed_version: "2.1.0", install_method: "native", latest_version: update_available ? "2.2.0" : "2.1.0", update_available, update_command: "x update", self_update: true, can_run: true, error: null })),
  "agent.usage_history": () => ({ agent: "claude", periods: [], error: null }),
  "git.status": () => ({ branch: "feat/tema-claro", upstream: "origin/feat/tema-claro", ahead: 2, behind: 0, changes: [
    { path: "apps/desktop/src/styles.css", code: "M " }, { path: "apps/desktop/src/lib/theme.ts", code: " M" }, { path: "docs/DESIGN.md", code: "??" }, { path: "src/velho.rs", code: " D" },
  ] }),
  "git.log": () => ["Novo seletor de modelos", "Merge do rebrand", "Renomeia Asaf para Apex", "Encerra processos travados", "Sincroniza clientes lentos"].map((subject, i) => ({
    hash: `${i}`.repeat(8), author: "Ana", date: new Date(now).toISOString(), subject, parents: i < 4 ? [`${i + 1}`.repeat(8)] : [],
    refs: i === 0 ? [{ name: "feat/tema-claro", kind: "head" }] : i === 1 ? [{ name: "origin/main", kind: "remote" }] : [],
  })),
  "git.diff": () => "diff --git a b\n@@ -1,2 +1,2 @@\n-  --bg: #111118;\n+  --bg-base: #191919;\n   color: red;\n",
  "git.prs": () => [],
  "fs.tree": () => [{ name: "src", path: "src", is_dir: true, children: [{ name: "App.tsx", path: "src/App.tsx", is_dir: false }] }, { name: "Cargo.toml", path: "Cargo.toml", is_dir: false }, { name: "README.md", path: "README.md", is_dir: false }],
  "fs.read": () => "import { useState } from \"react\";\n\n// comentário\nexport function App({ id }: Props) {\n  const [n, setN] = useState(42);\n  return <Button title=\"Olá\" onClick={() => setN(n + 1)} />;\n}\n",
  "term.open": () => ({ id: "term1" }),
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
  "thread.messages": ({ id }: any) => id === "c1" ? conversation : [{ id: "m1", thread_id: "th1", role: "user", content: "Pesquise...", created_at: now }, { id: "m2", thread_id: "th1", role: "tool", content: "Read: styles.css", created_at: now }, { id: "m3", thread_id: "th1", role: "assistant", content: "Encontrei as variáveis de tema.", created_at: now }],
  "task.move": ({ id, stage }: any) => { const t = tasks.find((x) => x.id === id); t.stage = stage; return t; },
  "task.create": (p: any) => { const t = { ...tasks[0], ...p, id: "n" + Date.now(), number: tasks.length + 1, attachments: [] }; tasks = [...tasks, t]; return t; },
  "pipeline.status": () => ({ max_concurrent: 2, running: 3, queued: 1, active: [] }),
};
const { api } = mockApi(new Proxy(h, { get: (o, k: string) => o[k] ?? (() => null) }));
localStorage.setItem("apex.view", query.get("view") ?? "tasks");
createRoot(document.getElementById("root")!).render(<ApiProvider api={api}><App /></ApiProvider>);

// roteiro de cliques, para fotografar menus e diálogos abertos (espera cada alvo aparecer)
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));
const target = (name: string) => {
  const all = [...document.querySelectorAll<HTMLElement>("button, .item, .file, article")];
  return all.find((e) => e.getAttribute("aria-label") === name) ?? all.find((e) => e.textContent?.includes(name));
};
void (async () => {
  for (const name of (query.get("do") ?? "").split("|").filter(Boolean)) {
    for (let i = 0; i < 40 && !target(name); i++) await pause(100);
    await pause(200);
    target(name)?.click();
  }
})();
