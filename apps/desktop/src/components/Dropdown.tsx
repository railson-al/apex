import { type CSSProperties, Fragment, type KeyboardEvent, type ReactNode, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useT } from "../i18n";
import { useAppRoot } from "./AppRoot";
import { Icon, type IconName } from "./Icon";
import { placePopover, rootScale } from "./placement";

export type DropdownOption<V extends string> = {
  value: V;
  label: string;
  /** Second, muted line. */
  hint?: string;
  /** Drawn before the label, in the list and in the button (an `AccountMark`). */
  mark?: ReactNode;
  disabled?: boolean;
  /** A rule above this row. */
  separator?: boolean;
};

/** A row that runs a callback and never becomes the value ("Add project…"). Drawn after the options, under a rule. */
export type DropdownAction = { label: string; onSelect: () => void; icon?: IconName };

type Props<V extends string> = {
  value: V;
  options: readonly DropdownOption<V>[];
  actions?: readonly DropdownAction[];
  onChange: (value: V) => void;
  /** Shown in the button when `value` is none of the options. */
  placeholder?: string;
  /** A filter field on top: for lists too long to scan. Focus moves to it while the menu is open. */
  search?: boolean;
  /** Class of the button, which brings its look: `input`, `btn ghost`, or a one-off like the heading picker. */
  className?: string;
  style?: CSSProperties;
  /** Width of the button in px, or full width. */
  width?: number;
  /** Least width of the open menu in px, for rows with long names or hints; the default is 220 or the button's width. */
  menuWidth?: number;
  /** Size of the chevron, 16 unless the button holds a heading. */
  chevron?: number;
  id?: string;
  title?: string;
  disabled?: boolean;
  "aria-label"?: string;
};

type Row<V extends string> = { type: "option"; option: DropdownOption<V> } | { type: "action"; action: DropdownAction };

const MAX_HEIGHT = 360;
const MIN_WIDTH = 220;
const ROW_HEIGHT = 40;
const TYPE_AHEAD_MS = 700;
/** Rows PageUp and PageDown move by. */
const PAGE = 8;
const MODIFIERS = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock"]);
/** Past this many rows the browser skips layout and paint of the ones out of view. */
const LONG = 80;

/** "Fábio" matches "fab": case and accents do not count. */
const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const enabled = <V extends string>(r: Row<V> | undefined) => r !== undefined && !(r.type === "option" && r.option.disabled);
const labelOf = <V extends string>(r: Row<V>) => (r.type === "option" ? r.option.label : r.action.label);

/**
 * The one dropdown of the app, with the model picker's surface. The button keeps focus the whole time
 * (the list is announced through `aria-activedescendant`), as the select-only combobox pattern says:
 * Up/Down/Home/End move, Enter or Space picks, Escape closes (and only the menu, inside a dialog),
 * Tab closes and moves on, and typing jumps to the next label that starts with it.
 * With `search` focus moves to the filter field instead, and typing filters.
 */
export function Dropdown<V extends string>({
  value, options, actions = [], onChange, placeholder, search, className, style, width, menuWidth, chevron = 16, id, title, disabled, "aria-label": ariaLabel,
}: Props<V>) {
  const t = useT();
  const root = useAppRoot();
  const trigger = useRef<HTMLButtonElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const typed = useRef({ text: "", at: 0 });
  const ownId = useId();
  const buttonId = id ?? `${ownId}b`;
  const listId = `${ownId}l`;
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(-1);
  const [pos, setPos] = useState<CSSProperties>({});

  const rows = useMemo<Row<V>[]>(() => {
    const q = fold(query.trim());
    const shown = q ? options.filter((o) => fold(o.label).includes(q)) : options;
    return [...shown.map((option): Row<V> => ({ type: "option", option })), ...actions.map((action): Row<V> => ({ type: "action", action }))];
  }, [options, actions, query]);
  const current = options.find((o) => o.value === value);

  const place = () => {
    const anchor = trigger.current;
    const height = Math.min(MAX_HEIGHT, rows.length * ROW_HEIGHT + 16 + (search ? 52 : 0));
    const p = placePopover(anchor, root, { width: Math.max(MIN_WIDTH, menuWidth ?? 0, anchor ? anchor.getBoundingClientRect().width / rootScale(root) : 0), height });
    setPos({ ...p, maxHeight: Math.min(Number(p.maxHeight) || MAX_HEIGHT, MAX_HEIGHT) });
  };
  // Placed when it opens and when the window changes, not when the list does (the menu would jump while typing).
  // biome-ignore lint/correctness/useExhaustiveDependencies: `place` reads the rows of the moment it opens
  useLayoutEffect(() => {
    if (!open) return;
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [open, root]);
  useLayoutEffect(() => {
    if (open && search) field.current?.focus();
  }, [open, search]);
  // The row under the keyboard stays in view; jsdom has no scrollIntoView.
  useEffect(() => {
    if (open) list.current?.querySelector(`[id="${listId}-${active}"]`)?.scrollIntoView?.({ block: "nearest" });
  }, [open, active, listId]);

  const step = (from: number, dir: 1 | -1): number => {
    for (let i = from + dir; i >= 0 && i < rows.length; i += dir) if (enabled(rows[i])) return i;
    return from;
  };
  const jump = (dir: 1 | -1) => {
    let at = active;
    for (let n = 0; n < PAGE; n++) at = step(at, dir);
    return at;
  };
  const edge = (dir: 1 | -1) => step(dir === 1 ? -1 : rows.length, dir);

  const openMenu = (at?: number) => {
    const selected = rows.findIndex((r) => r.type === "option" && r.option.value === value && !r.option.disabled);
    setQuery("");
    setActive(at ?? (selected >= 0 ? selected : edge(1)));
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  const activate = (row: Row<V> | undefined) => {
    if (!row || !enabled(row)) return;
    close();
    if (row.type === "action") row.action.onSelect();
    else if (row.option.value !== value) onChange(row.option.value);
  };
  const typeAhead = (key: string): number => {
    const now = Date.now();
    if (now - typed.current.at > TYPE_AHEAD_MS) typed.current.text = "";
    typed.current = { text: typed.current.text + fold(key), at: now };
    const text = typed.current.text;
    // One letter pressed again (and again) cycles through the labels that start with it.
    const repeated = [...text].every((c) => c === text[0]);
    const needle = repeated ? (text[0] ?? "") : text;
    const from = Math.max(repeated ? active + 1 : active, 0);
    for (let n = 0; n < rows.length; n++) {
      const i = (from + n) % rows.length;
      const r = rows[i];
      if (r && enabled(r) && fold(labelOf(r)).startsWith(needle)) return i;
    }
    return -1;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (e.nativeEvent.isComposing) return;
    const printable = e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey;
    if (!printable && !MODIFIERS.has(e.key)) typed.current.text = ""; // moving by hand ends the word being typed
    if (!open) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        openMenu();
      } else if (printable && !search) {
        e.preventDefault();
        const hit = typeAhead(e.key);
        if (hit >= 0) openMenu(hit);
      }
      return;
    }
    switch (e.key) {
      case "ArrowDown": e.preventDefault(); setActive(step(active, 1)); break;
      case "ArrowUp": e.preventDefault(); setActive(step(active, -1)); break;
      case "PageDown": e.preventDefault(); setActive(jump(1)); break;
      case "PageUp": e.preventDefault(); setActive(jump(-1)); break;
      case "Home": if (!search) { e.preventDefault(); setActive(edge(1)); } break;
      case "End": if (!search) { e.preventDefault(); setActive(edge(-1)); } break;
      case "Enter": e.preventDefault(); activate(rows[active]); break;
      case " ":
        if (!search) { e.preventDefault(); activate(rows[active]); }
        break;
      case "Escape":
        // Only the menu: a dialog around the button must stay open.
        e.preventDefault();
        e.stopPropagation();
        close();
        break;
      case "Tab":
        // Focus goes back to the button first, so the dialog's focus trap and the browser see it where it was.
        setOpen(false);
        trigger.current?.focus();
        break;
      default:
        if (printable && !search) {
          e.preventDefault();
          const hit = typeAhead(e.key);
          if (hit >= 0) setActive(hit);
        }
    }
  };

  const activeId = open && active >= 0 ? `${listId}-${active}` : undefined;
  const long = rows.length > LONG;
  let ruled = false; // the rule above the first action
  return (
    <>
      <button
        ref={trigger}
        id={buttonId}
        type="button"
        role="combobox"
        className={["dd-btn", className].filter(Boolean).join(" ")}
        style={width ? { width, flex: "none", ...style } : style}
        title={title}
        disabled={disabled}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={search ? undefined : activeId}
        onClick={() => (open ? close() : openMenu())}
        onKeyDown={onKeyDown}
        // Space is handled on keydown; without this the button would also "click" on keyup and toggle the menu back.
        onKeyUp={(e) => e.key === " " && e.preventDefault()}
      >
        <span className="dd-val ell">{current?.mark}{current?.label ?? placeholder ?? ""}</span>
        <span className="chev"><Icon name="chevronDown" size={chevron} /></span>
      </button>
      {open && createPortal(
        <div className="pk-layer dd-layer">
          <div className="pk-close" aria-hidden="true" onMouseDown={close} />
          <section className="pk pop dd" style={pos}>
            {search && (
              <div className="dd-search">
                <input
                  ref={field}
                  type="search"
                  className="input"
                  aria-label={t("dropdown.search")}
                  placeholder={t("dropdown.search")}
                  autoComplete="off"
                  spellCheck={false}
                  aria-controls={listId}
                  aria-activedescendant={activeId}
                  value={query}
                  onChange={(e) => {
                    setQuery(e.target.value);
                    setActive(0);
                  }}
                  onKeyDown={onKeyDown}
                />
              </div>
            )}
            {/* The mouse must not take focus from the button (or the field): Escape and Tab would stop working. */}
            <div ref={list} id={listId} role="listbox" aria-labelledby={buttonId} className="dd-list rol" onMouseDown={(e) => e.preventDefault()}>
              {rows.length === 0 && <div className="dd-empty">{t("dropdown.empty")}</div>}
              {rows.map((row, i) => {
                const action = row.type === "action" ? row.action : null;
                const option = row.type === "option" ? row.option : null;
                const rule = i > 0 && (action ? !ruled : !!option?.separator);
                if (action) ruled = true;
                const on = option !== null && option.value === value;
                const blocked = !enabled(row);
                const hint = option?.hint;
                return (
                  <Fragment key={option ? option.value : `\u0000${action?.label}`}>
                    {rule && <hr className="dd-rule" />}
                    {/* biome-ignore lint/a11y/useKeyWithClickEvents: the keyboard works on the button (or the field), which keeps focus; rows are its options */}
                    <div
                      id={`${listId}-${i}`}
                      role="option"
                      tabIndex={-1}
                      aria-selected={on}
                      aria-disabled={blocked || undefined}
                      className={`row opt dd-opt${i === active ? " act" : ""}${hint ? " two" : ""}${action ? " act-row" : ""}${long ? " long" : ""}`}
                      onMouseMove={() => !blocked && i !== active && setActive(i)}
                      onClick={() => activate(row)}
                    >
                      {option?.mark}
                      {action?.icon && <Icon name={action.icon} size={16} />}
                      <span className="col">
                        <span className="name ell">{labelOf(row)}</span>
                        {hint && <span className="sub ell">{hint}</span>}
                      </span>
                      {on && <span className="tick"><Icon name="check" size={18} /></span>}
                    </div>
                  </Fragment>
                );
              })}
            </div>
          </section>
        </div>,
        root,
      )}
    </>
  );
}
