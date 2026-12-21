import type { ReactNode } from "react";
import { isWebUrl, openExternal } from "./external";

/**
 * A small Markdown subset for agent text: paragraphs, bold, italic, inline code, fenced code,
 * lists, headings, links and tables (kept as preformatted text). It builds React nodes, so HTML
 * in the text stays text, and only http(s) links are links.
 */
type Inline =
  | { id: number; kind: "text" | "code"; text: string }
  | { id: number; kind: "strong" | "em"; children: Inline[] }
  | { id: number; kind: "link"; href: string; children: Inline[] };
export type Block =
  | { id: number; kind: "p" | "pre" | "code"; text: string; inline: Inline[] }
  | { id: number; kind: "h"; level: number; inline: Inline[] }
  | { id: number; kind: "ul" | "ol"; items: { id: number; inline: Inline[] }[] };

const INLINE = /`([^`]+)`|\*\*([^*]+)\*\*|\*([^*\s](?:[^*]*[^*\s])?)\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
const FENCE = /^\s*```/;
const HEADING = /^(#{1,6})\s+(.*)$/;
const ITEM = /^\s*(?:([-*+])|(\d+)[.)])\s+(.*)$/;

export function parseMarkdown(source: string): Block[] {
  let n = 0;
  const next = () => ++n;
  const inline = (text: string): Inline[] => {
    const out: Inline[] = [];
    let last = 0;
    for (const m of text.matchAll(INLINE)) {
      if (m.index > last) out.push({ id: next(), kind: "text", text: text.slice(last, m.index) });
      const [, code, strong, em, label, href] = m;
      if (code !== undefined) out.push({ id: next(), kind: "code", text: code });
      else if (strong !== undefined) out.push({ id: next(), kind: "strong", children: inline(strong) });
      else if (em !== undefined) out.push({ id: next(), kind: "em", children: inline(em) });
      else if (label !== undefined && href !== undefined) out.push({ id: next(), kind: "link", href, children: inline(label) });
      last = m.index + m[0].length;
    }
    if (last < text.length) out.push({ id: next(), kind: "text", text: text.slice(last) });
    return out;
  };

  const blocks: Block[] = [];
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  let i = 0;
  const special = (l: string) => FENCE.test(l) || HEADING.test(l) || ITEM.test(l) || l.trimStart().startsWith("|");
  while (i < lines.length) {
    const line = lines[i] ?? "";
    if (line.trim() === "") {
      i++;
    } else if (FENCE.test(line)) {
      const body: string[] = [];
      for (i++; i < lines.length && !FENCE.test(lines[i] ?? ""); i++) body.push(lines[i] ?? "");
      i++; // closing fence; a message still streaming has none yet
      blocks.push({ id: next(), kind: "code", text: body.join("\n"), inline: [] });
    } else if (HEADING.exec(line)) {
      const m = HEADING.exec(line);
      blocks.push({ id: next(), kind: "h", level: m?.[1]?.length ?? 1, inline: inline(m?.[2] ?? "") });
      i++;
    } else if (ITEM.test(line)) {
      const ordered = ITEM.exec(line)?.[2] !== undefined;
      const items: { id: number; inline: Inline[] }[] = [];
      for (; i < lines.length; i++) {
        const m = ITEM.exec(lines[i] ?? "");
        if (!m || (m[2] !== undefined) !== ordered) break;
        let text = m[3] ?? "";
        while (/^\s{2,}\S/.test(lines[i + 1] ?? "") && !ITEM.test(lines[i + 1] ?? "")) text += ` ${(lines[++i] ?? "").trim()}`;
        items.push({ id: next(), inline: inline(text) });
      }
      blocks.push({ id: next(), kind: ordered ? "ol" : "ul", items });
    } else if (line.trimStart().startsWith("|")) {
      const rows: string[] = [];
      for (; i < lines.length && (lines[i] ?? "").trimStart().startsWith("|"); i++) rows.push(lines[i] ?? "");
      blocks.push({ id: next(), kind: "pre", text: rows.join("\n"), inline: [] });
    } else {
      const rows: string[] = [];
      for (; i < lines.length && (lines[i] ?? "").trim() !== "" && (rows.length === 0 || !special(lines[i] ?? "")); i++) rows.push(lines[i] ?? "");
      blocks.push({ id: next(), kind: "p", text: "", inline: inline(rows.join("\n")) });
    }
  }
  return blocks;
}

function Inlines({ nodes }: { nodes: readonly Inline[] }): ReactNode {
  return nodes.map((n) => {
    switch (n.kind) {
      case "text":
        return n.text;
      case "code":
        return <code key={n.id} className="md-ic">{n.text}</code>;
      case "strong":
        return <strong key={n.id}><Inlines nodes={n.children} /></strong>;
      case "em":
        return <em key={n.id}><Inlines nodes={n.children} /></em>;
      case "link":
        return isWebUrl(n.href) ? (
          <a key={n.id} href={n.href} rel="noopener noreferrer" onClick={(e) => { e.preventDefault(); openExternal(n.href); }}>
            <Inlines nodes={n.children} />
          </a>
        ) : (
          <Inlines key={n.id} nodes={n.children} />
        );
      default:
        return null;
    }
  });
}

export function Markdown({ blocks }: { blocks: readonly Block[] }) {
  return (
    <>
      {blocks.map((b) => {
        switch (b.kind) {
          case "p":
            return <p key={b.id}><Inlines nodes={b.inline} /></p>;
          case "h": {
            const H = `h${Math.min(6, b.level + 2)}` as "h3" | "h4" | "h5" | "h6";
            return <H key={b.id} className="md-h"><Inlines nodes={b.inline} /></H>;
          }
          case "code":
            return <pre key={b.id} className="md-code"><code>{b.text}</code></pre>;
          case "pre":
            return <pre key={b.id} className="md-code">{b.text}</pre>;
          case "ul":
          case "ol": {
            const List = b.kind;
            return <List key={b.id}>{b.items.map((it) => <li key={it.id}><Inlines nodes={it.inline} /></li>)}</List>;
          }
          default:
            return null;
        }
      })}
    </>
  );
}
