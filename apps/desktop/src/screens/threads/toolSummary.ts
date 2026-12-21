import type { ActivityKind, ToolCall } from "../../types";

export type ToolRow = {
  kind: ActivityKind;
  /** Files for read and edit, calls for the rest. */
  count: number;
  failed: number;
  added: number;
  removed: number;
  /** Right-hand text: where the files are, or the command when there is only one. */
  detail: string;
};

const WHERE_MAX = 3;

/**
 * One row per kind of call, in the order each kind first appears ("Leu 9 arquivos", "Editou 4
 * arquivos +186 −22"). Calls still running are left out: the live line under the chat shows them.
 */
export function summarizeTools(calls: readonly ToolCall[]): ToolRow[] {
  const rows = new Map<ActivityKind, { calls: ToolCall[] }>();
  for (const c of calls) {
    if (c.status === "running") continue;
    const row = rows.get(c.activity.kind) ?? { calls: [] };
    row.calls.push(c);
    rows.set(c.activity.kind, row);
  }
  return [...rows].map(([kind, { calls: list }]) => {
    const targets = new Set(list.map((c) => c.activity.target));
    const byFile = kind === "read" || kind === "edit";
    const folders = [...new Set([...targets].filter((x) => x.includes("/")).map((x) => x.split("/")[0] ?? ""))];
    return {
      kind,
      count: byFile ? targets.size : list.length,
      failed: list.filter((c) => c.status === "failed").length,
      added: list.reduce((sum, c) => sum + (c.added ?? 0), 0),
      removed: list.reduce((sum, c) => sum + (c.removed ?? 0), 0),
      detail: kind === "read" ? folders.slice(0, WHERE_MAX).join(", ") : kind === "command" && list.length === 1 ? (list[0]?.activity.target ?? "") : "",
    };
  });
}
