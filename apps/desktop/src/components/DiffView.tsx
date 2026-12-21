import { useState } from "react";
import { useT } from "../i18n";
import type { DiffLine } from "../types";

/** Above this many lines the view scrolls inside a box and draws only the lines in view. */
export const VIRTUAL_ABOVE = 200;
const OVERSCAN = 10;

type Props = {
  lines: readonly DiffLine[];
  /** The engine cut the diff: a note is shown after the last line. */
  truncated?: boolean;
  /** "panel" is the threads side panel (12px gaps, 20.4px rows); "roomy" the board panel (14px, 21.6px). */
  density?: "panel" | "roomy";
  /** Height of the scroll box when the diff is long. */
  maxHeight?: number;
};

const SIGN = { context: " ", added: "+", removed: "-", hunk: "" } as const;

/**
 * Fixed row height, so a long diff needs no measuring: the rows in view are computed from
 * scrollTop and only those (plus a margin) are in the DOM. Short diffs render whole.
 */
export function DiffView({ lines, truncated, density = "panel", maxHeight = 480 }: Props) {
  const t = useT();
  const rowH = density === "panel" ? 20.4 : 21.6;
  const virtual = lines.length > VIRTUAL_ABOVE;
  const [top, setTop] = useState(0);

  const first = virtual ? Math.max(0, Math.floor(top / rowH) - OVERSCAN) : 0;
  const last = virtual ? Math.min(lines.length, Math.ceil((top + maxHeight) / rowH) + OVERSCAN) : lines.length;
  const rows = lines.slice(first, last);

  return (
    <div
      className={`diff${virtual ? " virtual" : ""}${density === "roomy" ? " roomy" : ""}`}
      style={virtual ? { maxHeight } : undefined}
      onScroll={virtual ? (e) => setTop(e.currentTarget.scrollTop) : undefined}
    >
      <div style={virtual ? { height: lines.length * rowH, paddingTop: first * rowH, boxSizing: "border-box" } : undefined}>
        {rows.map((l, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: diff lines have no id; the position in the file is their identity
          <div key={first + i} className={`diff-row ${l.kind}`} style={{ height: rowH, lineHeight: `${rowH}px` }}>
            <span className="sign">{SIGN[l.kind]}</span>
            <span>{l.text}</span>
          </div>
        ))}
      </div>
      {truncated && <div className="diff-note">{t("diff.truncated")}</div>}
    </div>
  );
}
