import {
  type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState,
} from "react";
import { useT } from "../i18n";
import { useAppRoot } from "./AppRoot";
import { Icon } from "./Icon";
import { rootScale } from "./placement";
import { osFamily } from "./WindowControls";

/** Arrow keys on the handle move it this many px. */
export const COLUMN_STEP = 16;
const EVENT = "apex:columns";
const PREFIX = "apex.column.";

export type ColumnName = "sidebar" | "panel" | "settings";
export type ColumnConfig = {
  name: ColumnName;
  side: "left" | "right";
  default: number;
  min: number;
  max: number;
  /** px the rest of the row needs: the central column's minimum, plus the frames around it. */
  reserve: number;
};
type Saved = { width: number; collapsed: boolean };

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

// ---- presentation state in localStorage (not app state), tolerant of anything that is in there
export function readColumn(id: string, cfg: Pick<ColumnConfig, "default" | "min" | "max">): Saved {
  let raw: unknown;
  try {
    raw = JSON.parse(localStorage.getItem(PREFIX + id) ?? "null");
  } catch {
    raw = null; // no storage, or junk in it
  }
  const o = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : {};
  const w = typeof o.width === "number" && Number.isFinite(o.width) ? Math.round(o.width) : cfg.default;
  return { width: clamp(w, cfg.min, cfg.max), collapsed: o.collapsed === true };
}

export function writeColumn(id: string, saved: Saved): void {
  try {
    localStorage.setItem(PREFIX + id, JSON.stringify(saved));
  } catch {
    // Storage full or blocked: the column still works for this session.
  }
}

export type SideColumnState = {
  id: string;
  name: ColumnName;
  side: "left" | "right";
  /** What is drawn now: the saved width, squeezed so the central column keeps its minimum. */
  width: number;
  min: number;
  max: number;
  collapsed: boolean;
  setCollapsed: (collapsed: boolean) => void;
  toggle: () => void;
  /** Attach to the column element (SideColumn does). */
  attach: (el: HTMLElement | null) => void;
  handle: {
    ref: (el: HTMLElement | null) => void;
    onPointerDown: (e: PointerEvent<HTMLElement>) => void;
    onPointerMove: (e: PointerEvent<HTMLElement>) => void;
    onPointerUp: () => void;
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => void;
    onDoubleClick: () => void;
  };
};

/**
 * Width and collapsed state of one side column, saved per `id`. While the handle is dragged the width goes
 * straight to the CSS variable of the column (no React render per pointer move) and is committed on release.
 * The window may be too small for the saved width: the drawn width gives way, and comes back when the window grows.
 */
export function useSideColumn(id: string, cfg: ColumnConfig): SideColumnState {
  const root = useAppRoot();
  const [saved, setSaved] = useState(() => readColumn(id, cfg));
  const [room, setRoom] = useState(Number.POSITIVE_INFINITY);
  const el = useRef<HTMLElement | null>(null);
  const grip = useRef<HTMLElement | null>(null);
  const drag = useRef<{ x: number; width: number; scale: number; live: number } | null>(null);
  const refocus = useRef<"show" | "hide" | null>(null);
  const { min, max, side, default: initial, reserve } = cfg;

  const limit = Math.max(min, Math.min(max, room));
  const width = clamp(saved.width, min, limit);

  const measure = useCallback(() => {
    const self = el.current;
    const total = root.clientWidth;
    if (!self || total === 0) return setRoom(Number.POSITIVE_INFINITY); // not laid out (yet)
    let others = 0;
    for (const c of root.querySelectorAll<HTMLElement>("[data-column]")) if (c !== self) others += c.offsetWidth;
    setRoom(Math.floor(total - others - reserve));
  }, [root, reserve]);
  useLayoutEffect(() => {
    measure();
    window.addEventListener("resize", measure);
    window.addEventListener(EVENT, measure); // another column changed: the room changed
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    watch?.observe(root);
    return () => {
      window.removeEventListener("resize", measure);
      window.removeEventListener(EVENT, measure);
      watch?.disconnect();
    };
  }, [measure, root]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: tells the other columns that the row changed
  useEffect(() => {
    window.dispatchEvent(new Event(EVENT));
  }, [width, saved.collapsed]);
  // Collapsing from a button or the keyboard must not leave focus on something that just disappeared.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once per change of `collapsed`
  useEffect(() => {
    const next = refocus.current;
    refocus.current = null;
    if (next) document.querySelector<HTMLElement>(`[data-column-${next}="${id}"]`)?.focus();
  }, [saved.collapsed]);

  const commit = (w: number) => {
    const next = { width: clamp(Math.round(w), min, max), collapsed: saved.collapsed };
    setSaved(next);
    writeColumn(id, next);
  };
  const setCollapsed = (collapsed: boolean) => {
    if (collapsed === saved.collapsed) return;
    const at = document.activeElement;
    if (collapsed && (at === document.body || el.current?.contains(at))) refocus.current = "show";
    if (!collapsed && at instanceof HTMLElement && at.dataset.columnShow === id) refocus.current = "hide";
    const next = { width: saved.width, collapsed };
    setSaved(next);
    writeColumn(id, next);
  };

  // Dragging the handle toward the content grows a left column and shrinks a right one.
  const dir = side === "left" ? 1 : -1;
  const paint = (w: number) => {
    el.current?.style.setProperty("--column-w", `${w}px`);
    grip.current?.setAttribute("aria-valuenow", String(w));
  };
  const end = () => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    el.current?.removeAttribute("data-dragging");
    commit(d.live);
  };

  return {
    id, name: cfg.name, side, width, min, max: limit, collapsed: saved.collapsed, setCollapsed,
    toggle: () => setCollapsed(!saved.collapsed),
    attach: (node) => {
      el.current = node;
    },
    handle: {
      ref: (node) => {
        grip.current = node;
      },
      onPointerDown: (e) => {
        if (e.button !== 0) return;
        e.preventDefault(); // no text selection while dragging
        e.currentTarget.setPointerCapture?.(e.pointerId);
        e.currentTarget.focus();
        drag.current = { x: e.clientX, width, scale: rootScale(root), live: width };
        el.current?.setAttribute("data-dragging", "");
      },
      onPointerMove: (e) => {
        const d = drag.current;
        if (!d) return;
        // The window may be zoomed: pointer positions are in screen px, widths in layout px.
        d.live = clamp(Math.round(d.width + (dir * (e.clientX - d.x)) / d.scale), min, limit);
        paint(d.live);
      },
      onPointerUp: end,
      onKeyDown: (e) => {
        const grow = side === "left" ? "ArrowRight" : "ArrowLeft";
        const shrink = side === "left" ? "ArrowLeft" : "ArrowRight";
        const next = e.key === grow ? width + COLUMN_STEP : e.key === shrink ? width - COLUMN_STEP : e.key === "Home" ? min : e.key === "End" ? limit : null;
        if (next === null) return;
        e.preventDefault();
        commit(clamp(next, min, limit));
      },
      onDoubleClick: () => commit(initial),
    },
  };
}

/**
 * The column's box: width from `--column-w`, hidden when collapsed (no width, not focusable), and the handle on its inner edge.
 * Put the column's own element (an `<aside>`, a panel) inside as `children`; it fills the box.
 */
export function SideColumn({ column, children }: { column: SideColumnState; children: ReactNode }) {
  const t = useT();
  const { handle } = column;
  return (
    <div
      ref={column.attach}
      className={`column column-${column.side}`}
      data-column={column.id}
      hidden={column.collapsed}
      style={{ "--column-w": `${column.width}px`, "--column-min": `${column.min}px` } as CSSProperties}
    >
      {children}
      {/* biome-ignore lint/a11y/useSemanticElements: a window splitter has no native element (<hr> cannot take focus or a value) */}
      <div
        ref={handle.ref}
        className="column-handle"
        role="separator"
        aria-orientation="vertical"
        aria-label={t("column.resize", { name: t(`column.${column.name}`) })}
        aria-valuenow={column.width}
        aria-valuemin={column.min}
        aria-valuemax={column.max}
        tabIndex={0}
        onPointerDown={handle.onPointerDown}
        onPointerMove={handle.onPointerMove}
        onPointerUp={handle.onPointerUp}
        onPointerCancel={handle.onPointerUp}
        onLostPointerCapture={handle.onPointerUp}
        onKeyDown={handle.onKeyDown}
        onDoubleClick={handle.onDoubleClick}
      />
    </div>
  );
}

/**
 * "hide" lives in the column's header; "show" in the header of the content beside it and only while the column is collapsed.
 * The title carries the shortcut when there is one.
 */
export function ColumnButton({ column, action, shortcut }: { column: SideColumnState; action: "hide" | "show"; shortcut?: string }) {
  const t = useT();
  if (action === "show" && !column.collapsed) return null;
  const label = t(`column.${column.name}.${action}`);
  return (
    <button
      type="button"
      className="ghost ibtn"
      aria-label={label}
      title={shortcut ? `${label} (${shortcut})` : label}
      {...{ [`data-column-${action}`]: column.id }}
      onClick={() => column.setCollapsed(action === "hide")}
    >
      <Icon name={column.side === "left" ? "panelLeft" : "panelRight"} />
    </button>
  );
}

/** Ctrl+B (Cmd+B on macOS) toggles the column. Left to the terminal, which needs its own Ctrl+B, and to open dialogs and popovers. */
export function useColumnShortcut(column: SideColumnState, key = "b"): void {
  const toggle = useRef(column.toggle);
  toggle.current = column.toggle;
  useEffect(() => {
    const mac = osFamily() === "mac";
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key.toLowerCase() !== key || e.altKey || e.shiftKey || e.defaultPrevented || e.isComposing) return;
      if (mac ? !e.metaKey || e.ctrlKey : !e.ctrlKey || e.metaKey) return;
      const target = e.target instanceof Element ? e.target : null;
      // A dialog, or a popover (picker, dropdown) that has taken over the keyboard, comes first.
      if (target?.closest(".xterm") || document.querySelector('[aria-modal="true"], .pk-layer')) return;
      e.preventDefault();
      toggle.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [key]);
}

/** Shown in tooltips: "Ctrl+B" or "⌘B". */
export const shortcutLabel = (key = "B"): string => (osFamily() === "mac" ? `⌘${key}` : `Ctrl+${key}`);
