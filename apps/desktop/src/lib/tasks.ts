/** Lógica pura do quadro Kanban de Tasks (funções imutáveis + persistência em localStorage). */

export type Lane = "backlog" | "todo" | "in_progress" | "review" | "done";

export const LANES: { id: Lane; title: string }[] = [
  { id: "backlog", title: "Backlog" },
  { id: "todo", title: "A fazer" },
  { id: "in_progress", title: "Em andamento" },
  { id: "review", title: "Em revisão" },
  { id: "done", title: "Concluído" },
];

export interface Task {
  id: string;
  title: string;
  description?: string;
  lane: Lane;
  createdAt: number;
}

export interface NewTask {
  title: string;
  description?: string;
  lane: Lane;
}

export type TaskPatch = Partial<Pick<Task, "title" | "description" | "lane">>;

export const STORAGE_KEY = "asaf.tasks";

const LANE_IDS = new Set<string>(LANES.map((l) => l.id));

export function newId(): string {
  const c = (globalThis as { crypto?: Crypto }).crypto;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/** Cards de uma raia, na ordem do array. */
export function tasksInLane(tasks: Task[], lane: Lane): Task[] {
  return tasks.filter((t) => t.lane === lane);
}

/** Adiciona um card no fim do array. Título vazio (após trim) é ignorado. */
export function addTask(tasks: Task[], input: NewTask): Task[] {
  const title = input.title.trim();
  if (!title) return tasks;
  const description = input.description?.trim();
  const task: Task = {
    id: newId(),
    title,
    lane: input.lane,
    createdAt: Date.now(),
    ...(description ? { description } : {}),
  };
  return [...tasks, task];
}

/**
 * Move o card para a raia. Se `beforeId` existir (e não for o próprio card),
 * insere antes dele na ordem do array; caso contrário, insere no fim.
 */
export function moveTask(tasks: Task[], id: string, lane: Lane, beforeId?: string): Task[] {
  const task = tasks.find((t) => t.id === id);
  if (!task) return tasks;
  const moved: Task = { ...task, lane };

  if (beforeId === id) {
    return tasks.map((t) => (t.id === id ? moved : t));
  }

  const rest = tasks.filter((t) => t.id !== id);
  const idx = beforeId === undefined ? -1 : rest.findIndex((t) => t.id === beforeId);
  if (idx < 0) return [...rest, moved];
  return [...rest.slice(0, idx), moved, ...rest.slice(idx)];
}

/** Aplica um patch. Título vazio (após trim) não altera o título. */
export function updateTask(tasks: Task[], id: string, patch: TaskPatch): Task[] {
  return tasks.map((t) => {
    if (t.id !== id) return t;
    const next: Task = { ...t };
    if (patch.title !== undefined) {
      const title = patch.title.trim();
      if (title) next.title = title;
    }
    if (patch.description !== undefined) {
      const description = patch.description.trim();
      if (description) next.description = description;
      else delete next.description;
    }
    if (patch.lane !== undefined && LANE_IDS.has(patch.lane)) next.lane = patch.lane;
    return next;
  });
}

export function removeTask(tasks: Task[], id: string): Task[] {
  return tasks.filter((t) => t.id !== id);
}

/** Desfaz uma exclusão: devolve o card à posição que tinha. */
export function restoreTask(tasks: Task[], task: Task, index: number): Task[] {
  return [...tasks.slice(0, index), task, ...tasks.slice(index)];
}

function isTask(value: unknown): value is Task {
  if (!value || typeof value !== "object") return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.id === "string" &&
    typeof v.title === "string" &&
    typeof v.lane === "string" && LANE_IDS.has(v.lane) &&
    typeof v.createdAt === "number" &&
    (v.description === undefined || typeof v.description === "string")
  );
}

/** Carrega os cards do localStorage. JSON inválido ou formato inesperado resulta em []. */
export function loadTasks(): Task[] {
  try {
    const raw = globalThis.localStorage?.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isTask).map((t) => {
      const task: Task = { id: t.id, title: t.title, lane: t.lane, createdAt: t.createdAt };
      if (t.description) task.description = t.description;
      return task;
    });
  } catch {
    return [];
  }
}

export function saveTasks(tasks: Task[]): void {
  try {
    globalThis.localStorage?.setItem(STORAGE_KEY, JSON.stringify(tasks));
  } catch {
    // armazenamento indisponível ou cheio: ignora
  }
}
