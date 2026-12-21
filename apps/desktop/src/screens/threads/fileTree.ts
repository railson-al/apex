import type { DirEntry } from "../../types";

/** On first open, the first folders (level by level) are opened too, so a small project shows its shape. */
export const AUTO_OPEN = 12;
const NOISE = new Set(["node_modules", "target", "dist", "build", "vendor"]);

/** Dependency and build folders and dotfolders stay closed unless the user opens them. */
export const isQuiet = (e: DirEntry) => NOISE.has(e.name) || e.name.startsWith(".");

/** Folder path ("" is the root) to its entries, for the folders loaded so far. */
export type Entries = Record<string, DirEntry[]>;

/** One visible line of the tree. `pos` and `size` say where it sits among its siblings. */
export type Row = { e: DirEntry; depth: number; parent: string; pos: number; size: number };

export function buildRows(entries: Entries, open: ReadonlySet<string>): Row[] {
  const rows: Row[] = [];
  const walk = (path: string, depth: number) => {
    const list = entries[path] ?? [];
    list.forEach((e, i) => {
      rows.push({ e, depth, parent: path, pos: i + 1, size: list.length });
      if (e.isDir && open.has(e.path)) walk(e.path, depth + 1);
    });
  };
  walk("", 0);
  return rows;
}

export type NavKey = "ArrowDown" | "ArrowUp" | "ArrowRight" | "ArrowLeft" | "Home" | "End";
export const NAV_KEYS: readonly string[] = ["ArrowDown", "ArrowUp", "ArrowRight", "ArrowLeft", "Home", "End"] satisfies NavKey[];
export const isNavKey = (key: string): key is NavKey => NAV_KEYS.includes(key);

/** What a key does from the row at `from`: move the selection, and/or open or close that folder. */
export type Move = { select?: string; open?: string; close?: string };

export function navigate(rows: readonly Row[], open: ReadonlySet<string>, from: string | null, key: NavKey): Move {
  const at = rows.findIndex((r) => r.e.path === from);
  const here = rows[at];
  if (!here) return key === "End" ? pick(rows.at(-1)) : pick(rows[0]);
  switch (key) {
    case "ArrowDown": return pick(rows[at + 1]);
    case "ArrowUp": return pick(rows[at - 1]);
    case "Home": return pick(rows[0]);
    case "End": return pick(rows.at(-1));
    case "ArrowRight": {
      if (!here.e.isDir) return {};
      if (!open.has(here.e.path)) return { open: here.e.path };
      const child = rows[at + 1];
      return child && child.parent === here.e.path ? pick(child) : {};
    }
    case "ArrowLeft": {
      if (here.e.isDir && open.has(here.e.path)) return { close: here.e.path };
      return here.parent === "" ? {} : { select: here.parent };
    }
  }
}

const pick = (row: Row | undefined): Move => (row ? { select: row.e.path } : {});

/**
 * What "expand" does. Every folder already loaded is opened, level after level; folders whose
 * contents are not known yet are opened too, but only `limit` of them, and they must be loaded
 * first (`load`). Quiet folders (node_modules, dotfolders...) stay as they are.
 */
export function planExpand(entries: Entries, open: ReadonlySet<string>, limit: number): { open: Set<string>; load: string[] } {
  const next = new Set(open);
  const load: string[] = [];
  const walk = (path: string) => {
    for (const e of entries[path] ?? []) {
      if (!e.isDir || (isQuiet(e) && !open.has(e.path))) continue;
      if (entries[e.path]) {
        next.add(e.path);
        walk(e.path);
      } else if (load.length < limit) load.push(e.path);
    }
  };
  walk("");
  return { open: next, load };
}

/** The level of the guide line a row draws as lit when the pointer is over `hot`'s subtree, or -1. */
export function litLevel(path: string, hot: string | null): number {
  if (!hot || !path.startsWith(`${hot}/`)) return -1;
  return hot.split("/").length - 1;
}
