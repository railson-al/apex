import { describe, expect, it } from "vitest";
import { threads } from "../../api/demoData";
import { boardTasks, byStage, discardsOutput, dropPosition, positionBetween, summary } from "./boardLogic";

const all = threads(1_700_000_000_000);
const get = (id: string) => {
  const t = all.find((x) => x.id === id);
  if (!t) throw new Error(id);
  return t;
};
const at = (id: string, position: number) => ({ ...get("csv"), id, position });

describe("positionBetween", () => {
  it("takes the midpoint, or steps off the single neighbour", () => {
    expect(positionBetween(1, 3)).toBe(2);
    expect(positionBetween(1, 2)).toBe(1.5);
    expect(positionBetween(4, undefined)).toBe(5);
    expect(positionBetween(undefined, 4)).toBe(3);
    expect(positionBetween(undefined, undefined)).toBe(1);
  });
  it("dropPosition places the task before the given one, or at the end", () => {
    const col = [at("a", 1), at("b", 2), at("c", 10)];
    expect(dropPosition(col, "b")).toBe(1.5);
    expect(dropPosition(col, "a")).toBe(0);
    expect(dropPosition(col, null)).toBe(11);
    expect(dropPosition([], null)).toBe(1);
  });
});

describe("board data", () => {
  it("hides merged tasks, filters by project and sorts by position", () => {
    expect(boardTasks(all, null)).toHaveLength(12);
    expect(boardTasks(all, "loja-web").every((t) => t.projectId === "loja-web")).toBe(true);
    expect(byStage(boardTasks(all, null)).todo.map((t) => t.id)).toEqual(["boleto", "notif"]);
  });
  it("keeps a merged task whose folder was kept, because it has changes that were never committed", () => {
    const next = get("next"); // merged, folder gone
    const kept = { ...next, note: { type: "worktree_kept", path: "/home/dev/.apex/worktrees/loja-web/next" } as const, worktree: "/home/dev/.apex/worktrees/loja-web/next" };
    expect(boardTasks([next], null)).toEqual([]);
    expect(boardTasks([kept], null)).toEqual([kept]);
    expect(byStage(boardTasks([kept], null)).done).toEqual([kept]);
  });
  it("counts running agents and tasks that wait for the user", () => {
    expect(summary(boardTasks(all, null))).toEqual({ working: 4, waiting: 4 });
  });
});

describe("discardsOutput", () => {
  it("asks only when going back would throw output away", () => {
    const withPlan = get("filtro"); // has a plan
    expect(discardsOutput(withPlan, "searching")).toBe(true);
    expect(discardsOutput(withPlan, "implementation")).toBe(false); // forward
    expect(discardsOutput(withPlan, "planning")).toBe(false); // same stage
    expect(discardsOutput(get("limite"), "todo")).toBe(false); // nothing produced yet
    expect(discardsOutput(get("login"), "implementation")).toBe(true); // the PR goes away
    expect(discardsOutput(get("pix"), "backlog")).toBe(true); // edits were made
  });
});
