/** Lógica pura da página Tasks (sem React, sem I/O). Só `loadLegacyTasks` lê o localStorage antigo. */
import {
  M,
  type DaemonNotification,
  type PermissionMode,
  type PipelineSettings,
  type PipelineStage,
  type StageConfig,
  type Task,
  type TaskPriority,
  type TaskStage,
  type TaskStatus,
} from "./protocol";

export interface LaneDef {
  id: TaskStage;
  title: string;
  /** Raia que aguarda uma ação humana (destaque visual). */
  human: boolean;
}

/** As 9 raias do quadro, na ordem da pipeline. `canceled` não é raia (ver `CANCELED_LANE`). */
export const LANES: LaneDef[] = [
  { id: "backlog", title: "Backlog", human: false },
  { id: "todo", title: "To Do", human: false },
  { id: "research", title: "Pesquisa", human: false },
  { id: "planning", title: "Planejamento", human: false },
  { id: "awaiting_approval", title: "Aprovação", human: true },
  { id: "implementing", title: "Implementação", human: false },
  { id: "review", title: "Review", human: false },
  { id: "pull_request", title: "Pull Request", human: true },
  { id: "done", title: "Done", human: false },
];

/** Coluna extra, exibida só com "Mostrar canceladas". */
export const CANCELED_LANE: LaneDef = { id: "canceled", title: "Canceladas", human: false };

export function boardLanes(showCanceled: boolean): LaneDef[] {
  return showCanceled ? [...LANES, CANCELED_LANE] : LANES;
}

export function laneTitle(stage: TaskStage): string {
  return [...LANES, CANCELED_LANE].find((l) => l.id === stage)?.title ?? stage;
}

export function isHumanStage(stage: TaskStage): boolean {
  return LANES.some((l) => l.id === stage && l.human);
}

/** Raias em que uma task pode ser criada (formulário "Nova task"). */
export const CREATE_STAGES: { value: "backlog" | "todo"; label: string }[] = [
  { value: "backlog", label: "Backlog" },
  { value: "todo", label: "To Do" },
];

export const PRIORITY_OPTIONS: { value: TaskPriority; label: string }[] = [
  { value: "low", label: "Baixa" },
  { value: "medium", label: "Média" },
  { value: "high", label: "Alta" },
  { value: "urgent", label: "Urgente" },
];

export function priorityLabel(p: TaskPriority): string {
  return PRIORITY_OPTIONS.find((o) => o.value === p)?.label ?? p;
}

export const STATUS_LABEL: Record<TaskStatus, string> = {
  idle: "Parada",
  queued: "Na fila",
  running: "Executando",
  waiting_human: "Aguardando você",
  blocked: "Bloqueada",
  error: "Erro",
};

/** Ordena por `queue_pos` e, em empate, por `created_at`. Não muta o array. */
export function sortTasks(tasks: Task[]): Task[] {
  return [...tasks].sort((a, b) => a.queue_pos - b.queue_pos || a.created_at - b.created_at);
}

/** Cards de uma raia, já ordenados por `queue_pos`. */
export function tasksInStage(tasks: Task[], stage: TaskStage): Task[] {
  return sortTasks(tasks.filter((t) => t.stage === stage));
}

/** Número de tasks que não estão canceladas (contador do cabeçalho). */
export function activeTaskCount(tasks: Task[]): number {
  return tasks.filter((t) => t.stage !== "canceled").length;
}

/** Insere ou substitui (por id) a task recebida. Entradas novas vão para o fim. */
export function applyTaskUpdated(tasks: Task[], task: Task): Task[] {
  const idx = tasks.findIndex((t) => t.id === task.id);
  if (idx < 0) return [...tasks, task];
  return tasks.map((t, i) => (i === idx ? task : t));
}

export function applyTaskDeleted(tasks: Task[], id: string): Task[] {
  return tasks.filter((t) => t.id !== id);
}

/**
 * Aplica uma notificação do daemon (`task.updated` / `task.deleted`) à lista.
 * Com `projectId`, ignora tasks de outros projetos. Retorna o mesmo array se nada mudar.
 */
export function applyTaskNotification(tasks: Task[], n: DaemonNotification, projectId?: string | null): Task[] {
  if (n.method === M.EV_TASK_UPDATED) {
    const task = (n.params as { task?: Task } | null)?.task;
    if (!task || typeof task.id !== "string") return tasks;
    if (projectId && task.project_id !== projectId) return tasks;
    return applyTaskUpdated(tasks, task);
  }
  if (n.method === M.EV_TASK_DELETED) {
    const id = (n.params as { id?: unknown } | null)?.id;
    if (typeof id !== "string") return tasks;
    return applyTaskDeleted(tasks, id);
  }
  return tasks;
}

/**
 * Atualização otimista do `task.move`: muda a raia e posiciona a task antes de
 * `beforeId` (ou no fim). Renumera `queue_pos` só da raia de destino.
 */
export function optimisticMove(tasks: Task[], id: string, stage: TaskStage, beforeId?: string): Task[] {
  const task = tasks.find((t) => t.id === id);
  if (!task) return tasks;
  const others = tasksInStage(tasks, stage).filter((t) => t.id !== id);
  const idx = beforeId ? others.findIndex((t) => t.id === beforeId) : -1;
  const pos = idx < 0 ? others.length : idx;
  const lane = [...others.slice(0, pos), { ...task, stage }, ...others.slice(pos)];
  const renumbered = new Map(lane.map((t, i) => [t.id, { ...t, queue_pos: i }]));
  return tasks.map((t) => renumbered.get(t.id) ?? t);
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1).replace(".", ",")} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1).replace(".", ",")} MB`;
}

export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

// ---- Pipeline (Fase 2) ----

/**
 * Raias que o usuário pode alimentar manualmente. As demais (pesquisa, planejamento,
 * aprovação, implementação, review, PR) são controladas pela pipeline.
 */
export const FREE_STAGES: TaskStage[] = ["backlog", "todo", "done", "canceled"];

/**
 * Pode soltar um card vindo da raia `from` na raia `to`? Reordenar dentro da mesma
 * raia vale sempre; entrar numa raia de origem livre vale só para as livres.
 */
export function canDropOn(to: TaskStage, from?: TaskStage | null): boolean {
  return from === to || FREE_STAGES.includes(to);
}

/** Tasks em etapa de trabalho: cancelar faz sentido (exceto em raias finais). */
export function isActiveStage(stage: TaskStage): boolean {
  return stage !== "backlog" && stage !== "done" && stage !== "canceled";
}

export const PIPELINE_STAGES: { value: PipelineStage; label: string; defaultMode: PermissionMode }[] = [
  { value: "research", label: "Pesquisa", defaultMode: "plan" },
  { value: "planning", label: "Planejamento", defaultMode: "plan" },
  { value: "implementing", label: "Implementação", defaultMode: "auto" },
  { value: "review", label: "Review", defaultMode: "plan" },
];

export const DEFAULT_PIPELINE: PipelineSettings = { max_concurrent: 2, max_review_attempts: 3, stages: {} };

/** Remove campos vazios (`null`/`undefined`) de uma etapa; `undefined` se nada sobrar (= herda tudo). */
export function cleanStageConfig(c: StageConfig | undefined): StageConfig | undefined {
  if (!c) return undefined;
  const out: StageConfig = {};
  for (const [k, v] of Object.entries(c)) if (v !== null && v !== undefined) (out as Record<string, unknown>)[k] = v;
  return Object.keys(out).length ? out : undefined;
}

// ---- Importação do quadro antigo (localStorage) ----

export const LEGACY_STORAGE_KEY = "apex.tasks";

export type LegacyLane = "backlog" | "todo" | "in_progress" | "review" | "done";

export interface LegacyTask {
  id: string;
  title: string;
  description?: string;
  lane: LegacyLane;
  createdAt: number;
}

const LEGACY_LANES = new Set<string>(["backlog", "todo", "in_progress", "review", "done"]);

function isLegacyTask(value: unknown): value is LegacyTask {
  if (!value || typeof value !== "object") return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.id === "string" &&
    typeof v.title === "string" &&
    typeof v.lane === "string" && LEGACY_LANES.has(v.lane) &&
    typeof v.createdAt === "number" &&
    (v.description === undefined || typeof v.description === "string")
  );
}

/** Cards do quadro antigo (localStorage). JSON inválido ou entradas malformadas são descartados. */
export function loadLegacyTasks(): LegacyTask[] {
  try {
    const raw = globalThis.localStorage?.getItem(LEGACY_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isLegacyTask);
  } catch {
    return [];
  }
}

/** Mapeamento para a importação: To Do continua em To Do; o resto vai para Backlog. */
export function legacyStage(lane: LegacyLane): "backlog" | "todo" {
  return lane === "todo" ? "todo" : "backlog";
}
