import { readDemoParams } from "../demoParams";
import type {
  Account, AgentStage, BaseRef, BoardConfig, CoreEvent, DirEntry, FileDiff, GitStatus, Item, ItemBody, ModelInfo, Note, ProgramStatus, Project, Provider,
  Settings, Snapshot, Stage, Thread, ThreadId,
} from "../types";
import type { Backend } from "./backend";
import { reviewStopped } from "../threadState";
import * as d from "./demoData";

export type DemoBackend = Backend & { dispose(): void };
export type DemoOptions = {
  /** Query string with the initial state, see src/demoParams.ts. */
  search?: string;
  now?: number;
  /** Delay before the simulated agent answers. The prototype waits 1.6 s. */
  replyDelayMs?: number;
  /** How long reading usage, refreshing models and updating a program take. Default 600 ms. */
  actionDelayMs?: number;
};

/** The version the demo's updater installs. */
const NEWEST: Record<string, string> = { claude: "2.1.353 (Claude Code)", codex: "codex-cli 0.179.0" };

const SIM_REPLY = ["Entendi. ", "Vou incluir isso ", "nesta etapa."];
const CHUNK_MS = 100;

const AGENT_STAGES: readonly Stage[] = ["searching", "planning", "implementation", "review"];

/** Mirrors the engine's `next_agent_stage`: the stage a task's picked model is for. */
function nextAgentStage(stage: Stage | null): AgentStage | null {
  if (stage === null) return null;
  if (stage === "backlog" || stage === "todo") return "searching";
  if (stage === "done") return "implementation";
  return AGENT_STAGES.includes(stage) ? (stage as AgentStage) : null;
}

/** In-memory backend with the prototype's data. It behaves like the engine: every change is an Event. */
export function createDemoBackend(options: DemoOptions = {}): DemoBackend {
  const now = options.now ?? Date.now();
  const replyDelay = options.replyDelayMs ?? 1600;
  const actionDelay = options.actionDelayMs ?? 600;
  const params = readDemoParams(options.search ?? (typeof location === "undefined" ? "" : location.search));

  let projects = d.projects();
  let accounts = d.accounts();
  const threads = new Map<ThreadId, Thread>(d.threads(now).map((t) => [t.id, t]));
  const items = new Map<ThreadId, Item[]>();
  for (const item of d.items(now)) items.set(item.threadId, [...(items.get(item.threadId) ?? []), item]);
  let settings: Settings = { ...d.settings(), ...params.settings };
  let defaultBoard: BoardConfig | null = d.board();
  const projectBoards = new Map<string, BoardConfig>();
  let usage = { conversations: 4e8, logs: 3e8, mergedWorktrees: 1.6e9 };
  let programs: ProgramStatus[] = d.programs();
  const committed = new Set<ThreadId>();
  let counter = 0;

  const listeners = new Set<(e: CoreEvent) => void>();
  const timers = new Set<ReturnType<typeof setTimeout>>();
  const replyTimers = new Map<ThreadId, ReturnType<typeof setTimeout>[]>();
  const emit = (e: CoreEvent) => {
    for (const l of [...listeners]) l(e);
  };
  const later = (ms: number, fn: () => void) => {
    const id = setTimeout(() => {
      timers.delete(id);
      fn();
    }, ms);
    timers.add(id);
    return id;
  };
  const pause = (ms: number) => new Promise<void>((resolve) => later(ms, resolve));
  const thread = (id: ThreadId): Thread => {
    const t = threads.get(id);
    if (!t) throw new Error(`unknown thread ${id}`);
    return t;
  };
  const patch = (id: ThreadId, change: Partial<Thread>) => {
    const next = { ...thread(id), ...change, updatedAt: Date.now() };
    threads.set(id, next);
    emit({ type: "thread", thread: next });
    return next;
  };
  const push = (id: ThreadId, body: ItemBody): Item => {
    const list = items.get(id) ?? [];
    const item: Item = { id: `${id}-${list.length + 1}-${++counter}`, threadId: id, seq: (list.at(-1)?.seq ?? 0) + 1, createdAt: Date.now(), body };
    items.set(id, [...list, item]);
    emit({ type: "item", item });
    return item;
  };
  const setItem = (id: ThreadId, itemId: string, body: ItemBody) => {
    const list = items.get(id) ?? [];
    const old = list.find((i) => i.id === itemId);
    if (!old) return;
    const item = { ...old, body };
    items.set(id, list.map((i) => (i.id === itemId ? item : i)));
    emit({ type: "item", item });
  };
  const reload = () => emit({ type: "reload" });

  /** The prototype's fake reply: a "reading" note right away, the answer after a pause, streamed in chunks. */
  function simulateReply(id: ThreadId) {
    for (const t of replyTimers.get(id) ?? []) clearTimeout(t);
    const t0 = later(replyDelay, () => {
      const item = push(id, { type: "agent", text: SIM_REPLY[0] ?? "" });
      const mine: ReturnType<typeof setTimeout>[] = [];
      SIM_REPLY.slice(1).forEach((text, i) => {
        mine.push(later((i + 1) * CHUNK_MS, () => emit({ type: "text_delta", thread_id: id, item_id: item.id, text })));
      });
      mine.push(later(SIM_REPLY.length * CHUNK_MS, () => patch(id, { note: { type: "working", activity: null } })));
      replyTimers.set(id, mine);
    });
    replyTimers.set(id, [t0]);
  }

  function say(id: ThreadId, text: string) {
    const first = !(items.get(id)?.length);
    push(id, { type: "user", text });
    patch(id, {
      status: "running",
      note: { type: "working", activity: { kind: "read", target: "sua mensagem" } },
      ...(first ? { title: text.slice(0, 48) } : {}),
    });
    simulateReply(id);
  }

  const STAGE_STATE: Partial<Record<Stage, { status: Thread["status"]; note: Note }>> = {
    backlog: { status: "queued", note: { type: "none" } },
    searching: { status: "running", note: { type: "starting" } },
    planning: { status: "running", note: { type: "working", activity: null } },
    implementation: { status: "running", note: { type: "starting" } },
    review: { status: "running", note: { type: "starting" } },
  };
  function toStage(id: ThreadId, stage: Stage, extra: Partial<Thread> = {}) {
    const queued = [...threads.values()].filter((t) => t.stage === "todo").length + 1;
    const state = stage === "todo" ? { status: "queued" as const, note: { type: "in_queue", position: queued } satisfies Note } : STAGE_STATE[stage];
    patch(id, { stage, ...state, ...extra });
  }

  function newThread(fields: Partial<Thread> & Pick<Thread, "projectId" | "title" | "selection">): Thread {
    const id = `n${++counter}`;
    const t: Thread = {
      id, description: "", status: "queued", note: { type: "none" }, permission: settings.defaultPermission, stage: null, position: threads.size + 1,
      branch: null, worktree: null, base: null, stageModels: {}, reviewRounds: 0, plan: null, research: null, review: null, pr: null,
      createdAt: Date.now(), updatedAt: Date.now(), ...fields,
    };
    threads.set(id, t);
    emit({ type: "thread", thread: t });
    return t;
  }

  // ---- terminal: a line editor that never runs anything, like the prototype
  const terms = new Map<string, { buffer: string }>();
  const out = (id: string, data: string) => emit({ type: "terminal_output", terminal_id: id, data });
  const ANSI_DIM = "\x1b[2m";
  const ANSI_RESET = "\x1b[0m";

  const dirEntries = (id: ThreadId, path: string): DirEntry[] => {
    const pix = id === "pix" && !committed.has(id);
    const marks: Record<string, DirEntry["change"]> = pix
      ? { "app/api/pix/route.ts": "added", "components/checkout/PixPayment.tsx": "added", "lib/pagamentos/webhook.ts": "modified", "lib/pedidos/expiracao.ts": "added" }
      : {};
    return (d.TREE[path] ?? []).map((raw) => {
      const isDir = raw.endsWith("/");
      const name = isDir ? raw.slice(0, -1) : raw;
      const full = path ? `${path}/${name}` : name;
      return { name, path: full, isDir, change: marks[full] ?? null };
    });
  };

  const missing = (id: string): never => {
    throw new Error(`demo: nothing to show for ${id}`);
  };

  const backend: DemoBackend = {
    snapshot: async (): Promise<Snapshot> => ({
      projects, accounts, threads: [...threads.values()], settings, board: defaultBoard,
      projectBoards: Object.fromEntries(projectBoards), programs,
    }),
    threadItems: async (threadId, beforeSeq, limit) => {
      const list = (items.get(threadId) ?? []).filter((i) => beforeSeq === null || i.seq < beforeSeq);
      return list.slice(-limit);
    },

    addProject: async (path) => {
      const project: Project = { id: `p${++counter}`, name: path.split("/").filter(Boolean).at(-1) ?? path, path, trusted: false, allowedAccounts: null };
      projects = [...projects, project];
      emit({ type: "project", project });
      return project;
    },
    trustProject: async (id) => {
      const p = projects.find((x) => x.id === id);
      if (!p) return;
      const project = { ...p, trusted: true };
      projects = projects.map((x) => (x.id === id ? project : x));
      emit({ type: "project", project });
    },
    removeProject: async (id) => {
      projects = projects.filter((p) => p.id !== id);
      emit({ type: "project_removed", project_id: id });
    },
    setAllowedAccounts: async (id, allowed) => {
      const p = projects.find((x) => x.id === id);
      if (!p) return;
      const project = { ...p, allowedAccounts: allowed };
      projects = projects.map((x) => (x.id === id ? project : x));
      emit({ type: "project", project });
    },

    connectAccount: async (provider: Provider, kind, name) => {
      const models: ModelInfo[] = [...d.MODELS_BY_PROVIDER[provider]];
      const account: Account = { id: `a${++counter}`, provider, kind, name: name.trim() || `Conta ${accounts.length + 1}`, slots: 1, inUse: 0, state: { type: "ready" }, models, email: null, plan: null, color: null };
      accounts = [...accounts, account];
      emit({ type: "account", account });
      return account;
    },
    setAccountKey: async (id) => {
      const a = accounts.find((x) => x.id === id);
      if (!a) return;
      const account: Account = { ...a, state: { type: "ready" } };
      accounts = accounts.map((x) => (x.id === id ? account : x));
      emit({ type: "account", account });
    },
    loginAccount: async (id) => {
      const a = accounts.find((x) => x.id === id);
      if (!a) return;
      const account: Account = { ...a, state: { type: "ready" } };
      accounts = accounts.map((x) => (x.id === id ? account : x));
      emit({ type: "account", account });
    },
    cancelLogin: async () => {},
    setAccountSlots: async (id, slots) => {
      const a = accounts.find((x) => x.id === id);
      if (!a) return;
      const account = { ...a, slots: Math.min(8, Math.max(1, slots)) };
      accounts = accounts.map((x) => (x.id === id ? account : x));
      emit({ type: "account", account });
    },
    updateAccount: async (id, name, color) => {
      const a = accounts.find((x) => x.id === id);
      const trimmed = name.trim();
      if (!a) throw new Error("account not found");
      if (trimmed === "" || [...trimmed].length > 60) throw new Error("invalid account name");
      const account = { ...a, name: trimmed, color };
      accounts = accounts.map((x) => (x.id === id ? account : x));
      emit({ type: "account", account });
    },
    disconnectAccount: async (id) => {
      accounts = accounts.filter((a) => a.id !== id);
      emit({ type: "account_removed", account_id: id });
    },

    listBranches: async (projectId) => d.branches(projectId),
    createThread: async (n) => {
      // As in the engine: a worktree thread gets an `apex/` branch and a folder of its own, from the base the settings (or the choice) say.
      const worktree: Partial<Thread> = {};
      if (n.workspace.type === "worktree") {
        const listed = d.branches(n.projectId);
        const fallback = settings.worktreeBase === "remote_default" && listed.hasRemote ? "remote" : "local";
        const base: BaseRef = n.workspace.base ?? { type: fallback, name: listed.default ?? "main" };
        const slug = n.text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || "thread";
        worktree.branch = `apex/${slug}`;
        worktree.worktree = `/home/dev/.apex/worktrees/${n.projectId}/${slug}`;
        worktree.base = base;
      }
      const t = newThread({ projectId: n.projectId, title: n.text.slice(0, 48), selection: n.selection, permission: n.permission, status: "running", ...worktree });
      say(t.id, n.text);
      return thread(t.id);
    },
    sendMessage: async (id, text) => say(id, text),
    stopThread: async (id) => {
      for (const t of replyTimers.get(id) ?? []) clearTimeout(t);
      patch(id, { status: "needs_you", note: { type: "stopped_by_user" } });
    },
    deleteThread: async (id) => {
      threads.delete(id);
      items.delete(id);
      emit({ type: "thread_removed", thread_id: id });
    },
    setThreadSelection: async (id, selection) => {
      // As in the engine: in a task the choice is for the stage its next run starts in.
      const t = thread(id);
      const stage = nextAgentStage(t.stage);
      patch(id, { selection, ...(stage ? { stageModels: { ...t.stageModels, [stage]: selection } } : {}) });
    },
    setThreadPermission: async (id, permission) => void patch(id, { permission }),
    answerPermission: async (id, requestId, decision) => {
      const found = (items.get(id) ?? []).find((i) => i.body.type === "permission" && i.body.request.id === requestId);
      if (found && found.body.type === "permission") setItem(id, found.id, { type: "permission", request: { ...found.body.request, decision } });
      patch(id, { status: "running", note: { type: "working", activity: null } });
    },

    createTask: async (n) => {
      const queued = [...threads.values()].filter((t) => t.stage === "todo").length + 1;
      const first = defaultBoard?.stages.searching?.selection ?? d.sel("cp", "opus", "medium");
      return newThread({
        projectId: n.projectId, title: n.title, description: n.description.trim() || "Sem descrição.", selection: first, stageModels: n.stageModels,
        stage: n.queue ? "todo" : "backlog", status: "queued", note: n.queue ? { type: "in_queue", position: queued } : { type: "none" },
      });
    },
    moveTask: async (id, stage, position) => toStage(id, stage, position === undefined ? {} : { position }),
    approvePlan: async (id) => {
      const impl = defaultBoard?.stages.implementation?.selection ?? thread(id).selection;
      push(id, { type: "user", text: "Plano aprovado." });
      push(id, { type: "stage_start", stage: "implementation", selection: impl });
      patch(id, { stage: "implementation", status: "running", selection: impl, note: { type: "starting" } });
    },
    approveReview: async (id) => {
      const t = thread(id);
      if (!reviewStopped(t)) throw new Error("the review is not waiting for your decision");
      push(id, { type: "approved_anyway" });
      const number = 190 + threads.size;
      const review = t.review && { ...t.review, verdict: "approved_anyway" as const };
      patch(id, {
        stage: "done", status: "needs_you", note: { type: "pr_open", number }, review,
        pr: {
          number, url: `https://github.com/demo/${t.projectId}/pull/${number}`, title: t.title, base: "main", state: "open", checks: [], files: [],
          reviewedBy: "claude", reviewSummary: t.review?.summary ?? null, openedAt: Date.now(),
        },
      });
    },
    requestPlanChange: async (id, text) => {
      push(id, { type: "user", text });
      patch(id, { stage: "planning", status: "running", note: { type: "working", activity: null } });
    },
    returnTask: async (id, text) => {
      if (text) push(id, { type: "user", text });
      const round = thread(id).reviewRounds + 1;
      patch(id, { stage: "implementation", status: "running", reviewRounds: round, note: { type: "returned_by_review", round } });
    },
    mergePr: async (id) => {
      const t = thread(id);
      patch(id, { status: "done", note: { type: "pr_merged", number: t.pr?.number ?? 0 }, pr: t.pr && { ...t.pr, state: "merged" } });
    },
    resumeThread: async (id) => void patch(id, { status: "running", note: { type: "working", activity: null } }),

    openThread: async () => {},
    gitStatus: async (id): Promise<GitStatus> => {
      const t = thread(id);
      const files = id === "pix" && !committed.has(id) ? d.PIX_FILES.map(({ path, change, added, removed }) => ({ path, change, added, removed })) : [];
      return { branch: t.branch ?? "main", files };
    },
    fileDiff: async (id, path): Promise<FileDiff> => {
      const f = d.PIX_FILES.find((x) => x.path === path);
      if (!f || id !== "pix") return missing(path);
      return { path, binary: false, lines: d.diffLines(f.diff), truncated: false };
    },
    commit: async (id) => {
      committed.add(id);
      emit({ type: "files_changed", thread_id: id });
    },
    listDir: async (id, path) => dirEntries(id, path),
    prRefresh: async (id) => thread(id).pr,
    prFileDiff: async (_id, path): Promise<FileDiff> => ({
      path, binary: false, truncated: false,
      lines: d.diffLines(path.endsWith("Login.tsx") ? d.LOGIN_DIFF : ["+// (demo) mudança omitida"]),
    }),

    terminalOpen: async (threadId) => {
      const id = `term-${++counter}`;
      terms.set(id, { buffer: "" });
      later(0, () => {
        const text = (d.TERMINAL[threadId] ?? []).map(([line, cmd]) => (cmd ? line : `${ANSI_DIM}${line}${ANSI_RESET}`)).join("\r\n");
        out(id, `${text}${text ? "\r\n" : ""}$ `);
      });
      return id;
    },
    terminalWrite: async (id, data) => {
      const term = terms.get(id);
      if (!term) return;
      for (const ch of data) {
        if (ch === "\r") {
          const cmd = term.buffer.trim();
          term.buffer = "";
          out(id, cmd === "clear" ? "\x1b[2J\x1b[H$ " : `\r\n${ANSI_DIM}Protótipo: comando não executado.${ANSI_RESET}\r\n$ `);
        } else if (ch === "\x7f") {
          if (term.buffer) {
            term.buffer = term.buffer.slice(0, -1);
            out(id, "\b \b");
          }
        } else if (ch >= " ") {
          term.buffer += ch;
          out(id, ch);
        }
      }
    },
    terminalResize: async () => {},
    terminalClose: async (id) => {
      terms.delete(id);
      emit({ type: "terminal_closed", terminal_id: id });
    },

    updateSettings: async (s) => {
      settings = s;
      reload();
    },
    updateBoard: async (projectId, board) => {
      if (projectId === null) defaultBoard = board;
      else if (board) projectBoards.set(projectId, board);
      else projectBoards.delete(projectId);
      reload();
    },
    dataUsage: async () => usage,
    cleanWorktrees: async () => {
      usage = { ...usage, mergedWorktrees: 0 };
    },
    exportData: async () => {},
    openLogsDir: async () => {},
    accountUsage: async (id) => {
      const account = accounts.find((a) => a.id === id);
      if (!account) throw new Error("account not found");
      if (account.kind !== "subscription") throw new Error("usage by API key is billed by the provider");
      await pause(actionDelay);
      return { windows: d.usage(now)[id] ?? [], readAt: Date.now() };
    },
    refreshModels: async () => {
      await pause(actionDelay);
    },
    updateProgram: async (provider) => {
      const current = programs.find((p) => p.name === provider);
      if (!current?.path) throw new Error(`program not found: ${provider}`);
      await pause(actionDelay);
      const after = NEWEST[provider] ?? current.version;
      programs = programs.map((p) => (p.name === provider ? { ...p, version: after } : p));
      reload();
      return { before: current.version, after };
    },
    deleteAllData: async () => {
      threads.clear();
      items.clear();
      usage = { conversations: 0, logs: 0, mergedWorktrees: 0 };
      reload();
    },

    subscribe: (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    dispose: () => {
      for (const t of timers) clearTimeout(t);
      timers.clear();
      listeners.clear();
    },
  };
  return backend;
}
