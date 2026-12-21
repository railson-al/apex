import { Icon } from "../../components/Icon";
import { type FileKind, fileKind } from "./fileKind";

/** What is drawn inside the page: a short label, or a small line drawing (24x24 box, same stroke as Icon). */
type Glyph = { label: string; size?: number } | { path: string };

const GLYPH: Record<FileKind, Glyph | null> = {
  markdown: { label: "MD" },
  javascript: { label: "JS" },
  typescript: { label: "TS" },
  python: { label: "PY" },
  rust: { label: "RS" },
  json: { label: "{}", size: 10.5 },
  css: { label: "#", size: 12 },
  html: { label: "<>", size: 10.5 },
  shell: { label: ">_", size: 10 },
  go: { label: "GO" },
  java: { label: "JV" },
  kotlin: { label: "KT" },
  yaml: { path: "M8 12h3M10 15.2h6M8 18.4h3" },
  image: { path: "M7.5 18.5l3-3.5 2.2 2.4 1.6-1.6 2.2 2.7M9.5 11.8h.01" },
  lock: { path: "M8.5 14.5h7v5h-7zM10 14.5v-1.4a2 2 0 0 1 4 0v1.4" },
  config: { path: "M8 12.5h8M8 17h8M10.5 11.2a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6M13.5 15.7a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6" },
  sql: { path: "M8 12.5c0-1 1.8-1.5 4-1.5s4 .5 4 1.5-1.8 1.5-4 1.5-4-.5-4-1.5M8 12.5v5c0 1 1.8 1.5 4 1.5s4-.5 4-1.5v-5" },
  text: { path: "M8 12h8M8 15.2h8M8 18.4h5" },
  file: null,
};

const PAGE = "M5 2h8.8l6.7 6.7V21a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1zM13.8 2v6.7h6.7";

type Props = { name: string; isDir: boolean; open?: boolean; size?: number };

/** Folder (closed or open) or a page whose mark and colour tell the file's family at a glance. */
export function FileIcon({ name, isDir, open = false, size = 20 }: Props) {
  if (isDir) return <Icon name={open ? "folderOpen" : "folder"} size={size} className="ficon fk-folder" />;
  const kind = fileKind(name);
  const glyph = GLYPH[kind];
  return (
    <svg
      width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7}
      strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ flex: "none" }} className={`ficon fk-${kind}`} data-kind={kind}
    >
      <path d={PAGE} />
      {glyph && ("path" in glyph ? <path d={glyph.path} strokeWidth={1.5} /> : (
        <text x="12" y="18" textAnchor="middle" fontSize={glyph.size ?? 9.5} stroke="none" fill="currentColor">{glyph.label}</text>
      ))}
    </svg>
  );
}
