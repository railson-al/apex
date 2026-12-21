import type { GroupBy, Project, Status, Thread } from "../../types";

export const STATUS_ORDER = ["needs_you", "failed", "running", "queued", "done"] as const satisfies readonly Status[];

export type Group = { key: string; project: Project | null; status: Status | null; items: Thread[] };

/**
 * Stable, so a card does not jump while its agent works: `updatedAt` is never used. The store's
 * order is `position`; threads with the same position (loose threads) show the newest first.
 */
const order = (a: Thread, b: Thread) => a.position - b.position || b.createdAt - a.createdAt || a.id.localeCompare(b.id);

/**
 * Sidebar groups. Backlog tasks belong to the board and are left out. A project without threads
 * still gets its group, so a project that was just added can be used; empty status groups are dropped.
 */
export function groupThreads(threads: readonly Thread[], projects: readonly Project[], by: GroupBy): Group[] {
  const shown = threads.filter((t) => t.stage !== "backlog").sort(order);
  if (by === "project") {
    return projects.map((p) => ({ key: p.id, project: p, status: null, items: shown.filter((t) => t.projectId === p.id) }));
  }
  return STATUS_ORDER.map((s) => ({ key: s, project: null, status: s, items: shown.filter((t) => t.status === s) })).filter((g) => g.items.length > 0);
}
