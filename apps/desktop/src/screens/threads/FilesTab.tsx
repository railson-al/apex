import { type KeyboardEvent, type MouseEvent, memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api";
import { FileDiff } from "../../components/FileDiff";
import { Icon } from "../../components/Icon";
import { type Key, useT } from "../../i18n";
import { getStore } from "../../store";
import { reportError } from "../../toast";
import type { ChangeKind, DirEntry, ThreadId } from "../../types";
import { FileIcon } from "./FileIcon";
import { AUTO_OPEN, type Entries, buildRows, isNavKey, isQuiet, litLevel, navigate, planExpand } from "./fileTree";

const MARK: Record<ChangeKind, Key> = { added: "threads.files.added", modified: "threads.files.modified", deleted: "threads.files.deleted", renamed: "threads.files.renamed" };

/** Left padding of a row, the width of one level, and where a level's guide line sits (under the folder's chevron). */
const PAD = 8;
const INDENT = 18;
const GUIDE = PAD + 7;

/** What the panel remembers while the tab is not on screen. */
export type TreeState = {
  open: ReadonlySet<string>;
  setOpen: (next: ReadonlySet<string>) => void;
  seeded: { current: boolean };
  selected: string | null;
  setSelected: (path: string | null) => void;
};

type RowProps = {
  e: DirEntry;
  depth: number;
  pos: number;
  size: number;
  open: boolean;
  selected: boolean;
  tabbable: boolean;
  /** Level of the guide line drawn lit in this row, or -1. */
  lit: number;
  mark: string | null;
};

/** Props are plain values so a row is drawn again only when something about it changed. */
const TreeRow = memo(function TreeRow({ e, depth, pos, size, open, selected, tabbable, lit, mark }: RowProps) {
  return (
    <div
      role="treeitem"
      aria-level={depth + 1}
      aria-posinset={pos}
      aria-setsize={size}
      aria-expanded={e.isDir ? open : undefined}
      aria-selected={selected}
      tabIndex={tabbable ? 0 : -1}
      data-path={e.path}
      className="tree-row"
      style={{ paddingLeft: PAD + depth * INDENT }}
    >
      {Array.from({ length: depth }, (_, level) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a row's guides are identified by their level
        <span key={level} className={`tree-guide${level === lit ? " lit" : ""}`} style={{ left: GUIDE + level * INDENT }} />
      ))}
      <span className="row-chev" style={{ opacity: e.isDir ? 1 : 0, transform: e.isDir && open ? "rotate(90deg)" : "none" }}><Icon name="chevronRight" size={14} /></span>
      <FileIcon name={e.name} isDir={e.isDir} open={open} />
      <span className="grow ell">{e.name}</span>
      {mark && <span className="row-mark">{mark}</span>}
    </div>
  );
});

const rowOf = (target: EventTarget): HTMLElement | null => (target instanceof Element ? target.closest<HTMLElement>('[role="treeitem"]') : null);

export function FilesTab({ threadId, tree }: { threadId: ThreadId; tree: TreeState }) {
  const t = useT();
  const [entries, setEntries] = useState<Entries>({});
  /** The file whose diff is shown instead of the tree. */
  const [diffPath, setDiffPath] = useState<string | null>(null);
  /** Bumps when the files change on disk, so an open diff is read again. */
  const [rev, setRev] = useState(0);
  /** The folder whose guide line is lit: the pointer is over it or inside it. */
  const [hot, setHot] = useState<string | null>(null);
  const open = useRef(tree.open);
  open.current = tree.open;
  const alive = useRef(true);
  const list = useRef<HTMLDivElement>(null);
  const treeEl = useRef<HTMLDivElement>(null);
  const scrollAt = useRef(0);
  const back = useRef<HTMLButtonElement>(null);
  /** Set when a diff is closed, so the keyboard returns to the tree. */
  const returning = useRef(false);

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
      let level = (fresh[""] ?? []).filter((e) => e.isDir && !isQuiet(e)).map((e) => e.path);
      while (level.length > 0 && next.size < AUTO_OPEN) {
        const take = level.slice(0, AUTO_OPEN - next.size);
        const lists = await loadMany(take);
        level = [];
        for (const p of take) {
          next.add(p);
          const children = lists[p] ?? [];
          found[p] = children;
          level.push(...children.filter((e) => e.isDir && !isQuiet(e)).map((e) => e.path));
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
      setRev((n) => n + 1);
      clearTimeout(timer);
      timer = setTimeout(run, 150);
    });
    return () => {
      alive.current = false;
      off();
      clearTimeout(timer);
    };
  }, [threadId]);

  const rows = useMemo(() => buildRows(entries, tree.open), [entries, tree.open]);
  const byPath = useMemo(() => new Map(rows.map((r) => [r.e.path, r.e])), [rows]);
  const tabbable = tree.selected && byPath.has(tree.selected) ? tree.selected : rows[0]?.e.path;

  const rowEl = (path: string | undefined) => Array.from(treeEl.current?.children ?? []).find((el): el is HTMLElement => el instanceof HTMLElement && el.dataset.path === path);

  const select = (path: string, focus: boolean) => {
    tree.setSelected(path);
    if (focus) rowEl(path)?.focus();
  };

  const setFolder = (path: string, wanted: boolean) => {
    const next = new Set(tree.open);
    if (!wanted) {
      next.delete(path);
      // A closed folder hides its rows: the selection goes to the folder instead of vanishing.
      if (tree.selected?.startsWith(`${path}/`)) tree.setSelected(path);
    } else {
      next.add(path);
      if (!entries[path]) void loadMany([path]).then((got) => alive.current && setEntries((p) => ({ ...p, ...got })), reportError);
    }
    tree.setOpen(next);
  };

  const openDiff = (path: string) => {
    scrollAt.current = list.current?.scrollTop ?? 0;
    setDiffPath(path);
  };
  const closeDiff = () => {
    returning.current = true;
    setDiffPath(null);
  };

  /** A folder opens or closes; a file with a change shows it; any other file is only selected. */
  const activate = (e: DirEntry) => {
    if (e.isDir) setFolder(e.path, !tree.open.has(e.path));
    else if (e.change) openDiff(e.path);
  };

  const onClick = (ev: MouseEvent) => {
    const path = rowOf(ev.target)?.dataset.path;
    const e = path === undefined ? undefined : byPath.get(path);
    if (!e) return;
    select(e.path, false);
    activate(e);
  };

  const onKeyDown = (ev: KeyboardEvent) => {
    if (ev.altKey || ev.ctrlKey || ev.metaKey) return;
    const path = rowOf(ev.target)?.dataset.path;
    const e = path === undefined ? undefined : byPath.get(path);
    if (!e) return;
    if (ev.key === "Enter" || ev.key === " ") {
      ev.preventDefault();
      select(e.path, false);
      activate(e);
      return;
    }
    if (!isNavKey(ev.key)) return;
    ev.preventDefault();
    const move = navigate(rows, tree.open, e.path, ev.key);
    if (move.open) setFolder(move.open, true);
    if (move.close) setFolder(move.close, false);
    if (move.select) select(move.select, true);
  };

  const light = (ev: { target: EventTarget }) => {
    const path = rowOf(ev.target)?.dataset.path;
    const e = path === undefined ? undefined : byPath.get(path);
    if (!e) return;
    setHot(e.isDir && tree.open.has(e.path) ? e.path : e.path.slice(0, Math.max(0, e.path.lastIndexOf("/"))));
  };

  const collapse = () => {
    tree.setOpen(new Set());
    if (tree.selected) tree.setSelected(tree.selected.split("/")[0] ?? null);
  };

  const expand = () => {
    const plan = planExpand(entries, tree.open, AUTO_OPEN);
    tree.setOpen(plan.open);
    if (plan.load.length === 0) return;
    void loadMany(plan.load).then((got) => {
      if (!alive.current) return;
      setEntries((p) => ({ ...p, ...got }));
      tree.setOpen(new Set([...open.current, ...plan.load]));
    }, reportError);
  };

  // A diff opens with the keyboard on its back button; closing it puts the list back where it was and the keyboard on the selected row.
  // biome-ignore lint/correctness/useExhaustiveDependencies: only a diff opening or closing moves the focus; rows come from this render
  useLayoutEffect(() => {
    if (diffPath !== null) return back.current?.focus();
    if (!returning.current) return;
    returning.current = false;
    if (list.current) list.current.scrollTop = scrollAt.current;
    rowEl(tabbable)?.focus({ preventScroll: true });
  }, [diffPath]);

  const mark = (e: DirEntry) => (e.change ? t(MARK[e.change]) : null);
  const shown = diffPath === null ? undefined : byPath.get(diffPath);
  const name = diffPath?.slice(diffPath.lastIndexOf("/") + 1) ?? "";

  return (
    <div className="panel-body files">
      {diffPath !== null && (
        <section className="files-diff" aria-label={t("threads.files.diff", { name })} onKeyDown={(ev) => ev.key === "Escape" && closeDiff()}>
          <div className="files-diff-head">
            <button type="button" className="ibtn ghost" aria-label={t("threads.files.back")} title={t("threads.files.back")} onClick={closeDiff} ref={back}>
              <Icon name="back" size={16} />
            </button>
            <FileIcon name={name} isDir={false} />
            <span className="grow ell" title={diffPath}>{name}</span>
            {shown && mark(shown) && <span className="row-mark">{mark(shown)}</span>}
          </div>
          <div className="files-diff-body rol">
            <FileDiff threadId={threadId} path={diffPath} refreshKey={rev} />
          </div>
        </section>
      )}
      <div className="files-tree" hidden={diffPath !== null}>
        <div className="tree-bar">
          <button type="button" className="ibtn ghost" aria-label={t("threads.files.expand")} title={t("threads.files.expand")} onClick={expand}><Icon name="expandAll" size={16} /></button>
          <button type="button" className="ibtn ghost" aria-label={t("threads.files.collapse")} title={t("threads.files.collapse")} disabled={tree.open.size === 0} onClick={collapse}><Icon name="collapseAll" size={16} /></button>
        </div>
        <div className="tree-list rol" ref={list}>
          <div role="tree" aria-label={t("threads.files.tree")} ref={treeEl} onClick={onClick} onKeyDown={onKeyDown} onMouseOver={light} onFocus={light} onMouseLeave={() => setHot(null)}>
            {rows.map(({ e, depth, pos, size }) => (
              <TreeRow
                key={e.path}
                e={e}
                depth={depth}
                pos={pos}
                size={size}
                open={tree.open.has(e.path)}
                selected={tree.selected === e.path}
                tabbable={tabbable === e.path}
                lit={litLevel(e.path, hot)}
                mark={mark(e)}
              />
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
