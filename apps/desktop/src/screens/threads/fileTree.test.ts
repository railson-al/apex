import { describe, expect, it } from "vitest";
import type { DirEntry } from "../../types";
import { type Entries, type Row, buildRows, isNavKey, litLevel, navigate, planExpand } from "./fileTree";

const dir = (path: string): DirEntry => ({ name: path.split("/").at(-1) ?? path, path, isDir: true, change: null });
const file = (path: string): DirEntry => ({ name: path.split("/").at(-1) ?? path, path, isDir: false, change: null });

const entries: Entries = {
  "": [dir("a"), dir("b"), dir("node_modules"), dir(".github"), file("z.md")],
  a: [dir("a/x"), file("a/f.ts")],
  "a/x": [file("a/x/g.py")],
  b: [],
};
const paths = (rows: readonly Row[]) => rows.map((r) => r.e.path);

describe("buildRows", () => {
  it("lists open folders' children under them, with depth, parent and place among siblings", () => {
    const rows = buildRows(entries, new Set(["a", "a/x"]));
    expect(paths(rows)).toEqual(["a", "a/x", "a/x/g.py", "a/f.ts", "b", "node_modules", ".github", "z.md"]);
    expect(rows.find((r) => r.e.path === "a/x/g.py")).toMatchObject({ depth: 2, parent: "a/x", pos: 1, size: 1 });
    expect(rows.find((r) => r.e.path === "z.md")).toMatchObject({ depth: 0, parent: "", pos: 5, size: 5 });
  });

  it("hides the children of a closed folder and of folders not loaded", () => {
    expect(paths(buildRows(entries, new Set()))).toEqual(["a", "b", "node_modules", ".github", "z.md"]);
    expect(paths(buildRows(entries, new Set(["node_modules"])))).toHaveLength(5);
  });
});

describe("navigate", () => {
  const open = new Set(["a"]);
  const rows = buildRows(entries, open); // a, a/x, a/f.ts, b, node_modules, .github, z.md

  it("moves down, up, to the first and to the last row, and stops at the ends", () => {
    expect(navigate(rows, open, "a", "ArrowDown")).toEqual({ select: "a/x" });
    expect(navigate(rows, open, "a/x", "ArrowUp")).toEqual({ select: "a" });
    expect(navigate(rows, open, "a", "ArrowUp")).toEqual({});
    expect(navigate(rows, open, "z.md", "ArrowDown")).toEqual({});
    expect(navigate(rows, open, "b", "Home")).toEqual({ select: "a" });
    expect(navigate(rows, open, "a", "End")).toEqual({ select: "z.md" });
  });

  it("Right opens a closed folder, then goes to its first child; it does nothing on a file or an empty folder", () => {
    expect(navigate(rows, open, "b", "ArrowRight")).toEqual({ open: "b" });
    expect(navigate(rows, open, "a", "ArrowRight")).toEqual({ select: "a/x" });
    expect(navigate(rows, open, "a/f.ts", "ArrowRight")).toEqual({});
    expect(navigate(buildRows(entries, new Set(["b"])), new Set(["b"]), "b", "ArrowRight")).toEqual({});
  });

  it("Left closes an open folder, otherwise goes to the parent; the top level has no parent", () => {
    expect(navigate(rows, open, "a", "ArrowLeft")).toEqual({ close: "a" });
    expect(navigate(rows, open, "a/f.ts", "ArrowLeft")).toEqual({ select: "a" });
    expect(navigate(rows, open, "a/x", "ArrowLeft")).toEqual({ select: "a" });
    expect(navigate(rows, open, "z.md", "ArrowLeft")).toEqual({});
  });

  it("starts at the first row, or the last for End, when nothing valid is selected", () => {
    expect(navigate(rows, open, null, "ArrowDown")).toEqual({ select: "a" });
    expect(navigate(rows, open, "gone", "End")).toEqual({ select: "z.md" });
    expect(navigate([], new Set(), null, "ArrowDown")).toEqual({});
  });

  it("knows its keys", () => {
    expect(["ArrowDown", "Home", "End"].every(isNavKey)).toBe(true);
    expect(isNavKey("Enter")).toBe(false);
  });
});

describe("planExpand", () => {
  it("opens every loaded folder, and asks to load the ones not loaded yet, up to the limit", () => {
    const wide: Entries = { "": ["a", "b", "c", "d"].map(dir), a: [dir("a/x"), dir("a/y")] };
    const plan = planExpand(wide, new Set(), 3);
    expect([...plan.open]).toEqual(["a"]);
    expect(plan.load).toEqual(["a/x", "a/y", "b"]); // `c` and `d` do not fit the limit
    expect(planExpand(wide, new Set(), 1).load).toEqual(["a/x"]);
  });

  it("leaves node_modules and dotfolders closed, unless they are open already", () => {
    const plan = planExpand({ ...entries, node_modules: [dir("node_modules/pkg")], ".github": [] }, new Set(), 12);
    expect([...plan.open].sort()).toEqual(["a", "a/x", "b"]);
    expect(plan.load).toEqual([]);
    const kept = planExpand({ ...entries, node_modules: [dir("node_modules/pkg")] }, new Set(["node_modules"]), 12);
    expect(kept.open.has("node_modules")).toBe(true);
    expect(kept.load).toEqual(["node_modules/pkg"]);
  });

  it("changes nothing when there is nothing to open", () => {
    expect(planExpand({ "": [file("a.md")] }, new Set(), 12)).toEqual({ open: new Set(), load: [] });
  });
});

describe("litLevel", () => {
  it("is the level of the hovered folder's guide for rows inside it, -1 elsewhere", () => {
    expect(litLevel("a/x/g.py", "a/x")).toBe(1);
    expect(litLevel("a/f.ts", "a")).toBe(0);
    expect(litLevel("ab/f.ts", "a")).toBe(-1);
    expect(litLevel("a/f.ts", null)).toBe(-1);
    expect(litLevel("a/f.ts", "")).toBe(-1);
  });
});
