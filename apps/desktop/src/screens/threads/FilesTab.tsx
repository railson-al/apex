import { useEffect, useRef, useState } from "react";
import { api } from "../../api";
import { Icon } from "../../components/Icon";
import { type Key, useT } from "../../i18n";
import { getStore } from "../../store";
import { reportError } from "../../toast";
import type { ChangeKind, DirEntry, ThreadId } from "../../types";

/** On first open, the first folders (level by level) are opened too, so a small project shows its shape. */
const AUTO_OPEN = 12;
const NOISE = new Set(["node_modules", "target", "dist", "build", "vendor"]);
const MARK: Record<ChangeKind, Key> = { added: "threads.files.added", modified: "threads.files.modified", deleted: "threads.files.deleted", renamed: "threads.files.renamed" };

export type TreeState = { open: ReadonlySet<string>; setOpen: (next: ReadonlySet<string>) => void; seeded: { current: boolean } };

type Entries = Record<string, DirEntry[]>;

export function FilesTab({ threadId, tree }: { threadId: ThreadId; tree: TreeState }) {
  const t = useT();
  const [entries, setEntries] = useState<Entries>({});
  const open = useRef(tree.open);
  open.current = tree.open;
  const alive = useRef(true);

  const loadMany = async (paths: readonly string[]): Promise<Entries> => {
    const lists = await Promise.all(paths.map((p) => api.listDir(threadId, p)));
    return Object.fromEntries(paths.map((p, i) => [p, lists[i] ?? []]));
  };

  // biome-ignore lint/correctness/useExhaustiveDependencies: loads when the tab opens; later changes come from events and clicks
  useEffect(() => {
    alive.current = true;
    const refresh = async () => {
      const seeded = tree.seeded.current;
      const fresh = await loadMany(["", ...open.current]);
      if (!alive.current) return;
      setEntries((prev) => ({ ...prev, ...fresh }));
      if (seeded) return;
      // First time: open the first folders, breadth first.
      const next = new Set<string>();
      const found: Entries = {};
      let level = (fresh[""] ?? []).filter((e) => e.isDir && !NOISE.has(e.name) && !e.name.startsWith(".")).map((e) => e.path);
      while (level.length > 0 && next.size < AUTO_OPEN) {
        const take = level.slice(0, AUTO_OPEN - next.size);
        const lists = await loadMany(take);
        level = [];
        for (const p of take) {
          next.add(p);
          const list = lists[p] ?? [];
          found[p] = list;
          level.push(...list.filter((e) => e.isDir && !NOISE.has(e.name) && !e.name.startsWith(".")).map((e) => e.path));
        }
      }
      if (!alive.current) return;
      tree.seeded.current = true;
      setEntries((prev) => ({ ...prev, ...found }));
      tree.setOpen(next);
    };
    const run = () => void refresh().catch(reportError);
    run();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = getStore().backend.subscribe((e) => {
      if (e.type !== "files_changed" || e.thread_id !== threadId) return;
      clearTimeout(timer);
      timer = setTimeout(run, 150);
    });
    return () => {
      alive.current = false;
      off();
      clearTimeout(timer);
    };
  }, [threadId]);

  const toggle = (path: string) => {
    const next = new Set(tree.open);
    if (next.has(path)) next.delete(path);
    else {
      next.add(path);
      if (!entries[path]) void loadMany([path]).then((got) => alive.current && setEntries((p) => ({ ...p, ...got })), reportError);
    }
    tree.setOpen(next);
  };

  const rows: { e: DirEntry; depth: number }[] = [];
  const walk = (path: string, depth: number) => {
    for (const e of entries[path] ?? []) {
      rows.push({ e, depth });
      if (e.isDir && tree.open.has(e.path)) walk(e.path, depth + 1);
    }
  };
  walk("", 0);

  return (
    <div className="rol panel-body files">
      {rows.map(({ e, depth }) => {
        const inner = (
          <>
            <span className="row-chev" style={{ opacity: e.isDir ? 1 : 0, transform: e.isDir && tree.open.has(e.path) ? "rotate(90deg)" : "none" }}><Icon name="chevronRight" size={14} /></span>
            <span className="grow ell">{e.name}</span>
            {e.change && <span className="row-mark">{t(MARK[e.change])}</span>}
          </>
        );
        const style = { paddingLeft: 8 + depth * 18 };
        return e.isDir ? (
          <button key={e.path} type="button" className="row file-row" aria-expanded={tree.open.has(e.path)} style={style} onClick={() => toggle(e.path)}>{inner}</button>
        ) : (
          <div key={e.path} className="file-row" style={style}>{inner}</div>
        );
      })}
    </div>
  );
}
