import type { AgentStage, BoardConfig, Selection, Stage, Thread } from "../../types";

export const STAGES: readonly Stage[] = ["backlog", "todo", "searching", "planning", "implementation", "review", "done"];
export const AGENT_STAGES: readonly AgentStage[] = ["searching", "planning", "implementation", "review"];
/** Columns whose order the user sets by hand. The agent stages are ordered by the engine. */
const REORDERABLE: readonly Stage[] = ["backlog", "todo"];

export const isAgentStage = (s: Stage): s is AgentStage => (AGENT_STAGES as readonly Stage[]).includes(s);
export const canReorder = (s: Stage): boolean => REORDERABLE.includes(s);
const index = (s: Stage) => STAGES.indexOf(s);

/** The PR was merged but the folder stayed, because it has changes that were never committed: the user still has something to do there. */
export const folderKept = (t: Pick<Thread, "note">): boolean => t.note.type === "worktree_kept";

/** Tasks on the board: threads with a stage, minus the ones whose PR was merged (they leave the board), unless their folder was kept. */
export function boardTasks(threads: readonly Thread[], projectId: string | null): Thread[] {
  return threads.filter((t) => t.stage !== null && (t.pr?.state !== "merged" || folderKept(t)) && (!projectId || t.projectId === projectId));
}

export function byStage(tasks: readonly Thread[]): Record<Stage, Thread[]> {
  const out = Object.fromEntries(STAGES.map((s) => [s, [] as Thread[]])) as Record<Stage, Thread[]>;
  for (const t of tasks) if (t.stage) out[t.stage].push(t);
  for (const list of Object.values(out)) list.sort((a, b) => a.position - b.position || a.createdAt - b.createdAt);
  return out;
}

/** Agents running, and tasks that wait for the user (needs you or failed). */
export function summary(tasks: readonly Thread[]): { working: number; waiting: number } {
  return {
    working: tasks.filter((t) => t.status === "running").length,
    waiting: tasks.filter((t) => t.status === "needs_you" || t.status === "failed").length,
  };
}

/** Midpoint between the neighbours, so one move rewrites one task. */
export function positionBetween(prev: number | undefined, next: number | undefined): number {
  if (prev !== undefined && next !== undefined) return (prev + next) / 2;
  if (prev !== undefined) return prev + 1;
  if (next !== undefined) return next - 1;
  return 1;
}

/** `column` is the target column without the dragged task; `beforeId` null drops at the end. */
export function dropPosition(column: readonly Thread[], beforeId: string | null): number {
  const found = beforeId === null ? -1 : column.findIndex((t) => t.id === beforeId);
  const at = found < 0 ? column.length : found;
  return positionBetween(column[at - 1]?.position, column[at]?.position);
}

/** Moving back throws away what the later stages produced, so only then does it need a confirmation. */
export function discardsOutput(t: Thread, target: Stage): boolean {
  if (!t.stage || index(target) >= index(t.stage)) return false;
  const at = index(t.stage);
  const produced: readonly (readonly [Stage, boolean])[] = [
    ["searching", t.research !== null],
    ["planning", t.plan !== null],
    // Editing starts with the stage, and nothing on the thread tells how much was edited.
    ["implementation", at >= index("implementation")],
    ["review", at >= index("review") || t.reviewRounds > 0],
    ["done", t.pr !== null],
  ];
  return produced.some(([stage, has]) => has && index(stage) > index(target));
}

export function stageSelection(cfg: BoardConfig | null, stage: AgentStage): Selection | null {
  return cfg?.stages[stage]?.selection ?? null;
}

export const sameSelection = (a: Selection | null, b: Selection | null): boolean =>
  a === b || (!!a && !!b && a.accountId === b.accountId && a.model === b.model && a.effort === b.effort);
