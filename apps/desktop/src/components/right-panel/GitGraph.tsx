import { useMemo, useState } from "react";
import type { Commit } from "../../lib/protocol";
import { layoutGraph, type Edge, type GraphRow } from "../../lib/gitGraph";
import { Icon } from "../common/Icon";

const ROW = 24, LANE = 12, PAD = 9;
/** Além disso as colunas se sobrepõem na última, para o texto não sumir. */
const MAX_LANES = 8;
const x = (lane: number) => PAD + Math.min(lane, MAX_LANES - 1) * LANE;
const color = (lane: number) => `var(--lane-${lane % 5})`;

const path = (e: Edge, y0: number, y1: number) => {
  const [a, b] = [x(e.from), x(e.to)];
  if (a === b) return `M${a} ${y0}V${y1}`;
  const m = (y0 + y1) / 2;
  return `M${a} ${y0}C${a} ${m} ${b} ${m} ${b} ${y1}`;
};

/** Histórico como gráfico: uma linha por commit; clicar mostra hash, autor e data. */
export function GitGraph({ commits }: { commits: Commit[] }) {
  const rows = useMemo(() => layoutGraph(commits), [commits]);
  const width = useMemo(() => {
    const lanes = Math.max(1, ...rows.map((r) => Math.max(r.col, ...r.open, ...r.top.map((e) => e.from)) + 1));
    return PAD * 2 + (Math.min(lanes, MAX_LANES) - 1) * LANE;
  }, [rows]);
  const [open, setOpen] = useState<string | null>(null);
  return (
    <ul className="graph">
      {rows.map((r) => (
        <Row key={r.commit.hash} row={r} width={width} open={open === r.commit.hash} onToggle={() => setOpen(open === r.commit.hash ? null : r.commit.hash)} />
      ))}
    </ul>
  );
}

function Row({ row, width, open, onToggle }: { row: GraphRow; width: number; open: boolean; onToggle: () => void }) {
  const { commit: c, col } = row;
  const head = c.refs.some((r) => r.kind === "head");
  return (
    <li>
      <button type="button" className={`graph-row ${head ? "head" : ""}`} aria-expanded={open} title={`${c.subject}\n${c.author} · ${c.hash}`} onClick={onToggle}>
        <svg width={width} height={ROW} aria-hidden>
          {row.top.map((e, i) => <path key={`t${i}`} d={path(e, 0, ROW / 2)} stroke={color(e.lane)} />)}
          {row.bottom.map((e, i) => <path key={`b${i}`} d={path(e, ROW / 2, ROW)} stroke={color(e.lane)} />)}
          <circle cx={x(col)} cy={ROW / 2} r={head ? 4.5 : 3.5} stroke={color(col)} fill={head ? "var(--bg-base)" : color(col)} />
        </svg>
        <span className="graph-subject">{c.subject}</span>
        <span className="graph-author">{c.author}</span>
        {c.refs.map((r) => (
          <span key={`${r.kind}:${r.name}`} className={`graph-ref ${r.kind}`}>
            <Icon name={r.kind === "remote" ? "globe" : r.kind === "tag" ? "star" : "git-branch"} size={11} />
            <span className="graph-ref-name">{r.name}</span>
          </span>
        ))}
      </button>
      {open && (
        <div className="graph-detail" style={{ paddingLeft: width + 12 }}>
          {row.open.map((l) => <i key={l} style={{ left: x(l) - 0.75, background: color(l) }} />)}
          <span className="graph-detail-subject">{c.subject}</span>
          <span><code>{c.hash}</code> · {c.author} · {new Date(c.date).toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" })}</span>
        </div>
      )}
    </li>
  );
}
