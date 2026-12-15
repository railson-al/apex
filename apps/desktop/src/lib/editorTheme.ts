import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";

/** Cores do editor: variáveis de `styles.css`, então acompanham o tema claro/escuro. */
const c = {
  bg: "var(--bg)", panel: "var(--panel)", line: "var(--code-line)", sel: "rgb(82 102 235 / .32)",
  text: "var(--text)", muted: "var(--muted)", faint: "var(--faint)",
  indigo: "var(--code-keyword)", glow: "var(--glow)", warm: "var(--warn)", green: "var(--ok)", rose: "var(--err)",
};

const view = (dark: boolean) => EditorView.theme({
  "&": { backgroundColor: c.bg, color: c.text, height: "100%" },
  ".cm-content": { caretColor: c.glow, fontFamily: "var(--font-mono)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: c.glow },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: c.sel },
  ".cm-gutters": { backgroundColor: c.bg, color: c.faint, border: "none" },
  ".cm-activeLine": { backgroundColor: c.line },
  ".cm-activeLineGutter": { backgroundColor: c.line, color: c.muted },
  ".cm-matchingBracket": { backgroundColor: "var(--accent-soft)", outline: "none" },
  ".cm-tooltip": { backgroundColor: c.panel, border: "1px solid var(--border-strong)", borderRadius: "10px" },
  ".cm-panels": { backgroundColor: c.panel, color: c.text },
}, { dark });

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword], color: c.indigo },
  { tag: [t.string, t.special(t.string), t.regexp], color: c.green },
  { tag: [t.number, t.bool, t.null, t.atom], color: c.warm },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: c.glow },
  { tag: [t.typeName, t.className, t.namespace], color: c.warm },
  { tag: [t.propertyName, t.attributeName], color: "var(--code-property)" },
  { tag: [t.comment, t.lineComment, t.blockComment], color: c.faint, fontStyle: "italic" },
  { tag: [t.heading], color: c.glow, fontWeight: "600" },
  { tag: [t.link, t.url], color: c.glow, textDecoration: "underline" },
  { tag: [t.invalid], color: c.rose },
  { tag: [t.operator, t.punctuation], color: c.muted },
]);

export const apexEditorTheme = {
  dark: [view(true), syntaxHighlighting(highlight)],
  light: [view(false), syntaxHighlighting(highlight)],
};
