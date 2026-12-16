import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";

/** Cores do editor: variáveis de `styles.css`, então acompanham o tema claro/escuro. */
const c = {
  bg: "var(--bg-base)", pop: "var(--bg-elevated)", line: "var(--code-line)", sel: "var(--code-selection)",
  text: "var(--content-primary)", muted: "var(--content-secondary)", faint: "var(--content-tertiary)",
  keyword: "var(--code-keyword)", fn: "var(--code-function)", number: "var(--code-number)", string: "var(--code-string)",
  property: "var(--code-property)", err: "var(--err)",
};

const view = (dark: boolean) => EditorView.theme({
  "&": { backgroundColor: c.bg, color: c.text, height: "100%" },
  ".cm-content": { caretColor: c.text, fontFamily: "var(--font-mono)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: c.text },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: c.sel },
  ".cm-gutters": { backgroundColor: c.bg, color: c.faint, border: "none" },
  ".cm-activeLine": { backgroundColor: c.line },
  ".cm-activeLineGutter": { backgroundColor: c.line, color: c.muted },
  ".cm-matchingBracket": { backgroundColor: "var(--accent-soft)", outline: "none" },
  ".cm-tooltip": { backgroundColor: c.pop, border: "none", borderRadius: "var(--r-card)", boxShadow: "var(--shadow-lg)" },
  ".cm-panels": { backgroundColor: c.pop, color: c.text },
}, { dark });

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword], color: c.keyword },
  { tag: [t.string, t.special(t.string), t.regexp], color: c.string },
  { tag: [t.number, t.bool, t.null, t.atom], color: c.number },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: c.fn },
  { tag: [t.typeName, t.className, t.namespace], color: c.number },
  { tag: [t.propertyName, t.attributeName], color: c.property },
  { tag: [t.comment, t.lineComment, t.blockComment], color: c.faint, fontStyle: "italic" },
  { tag: [t.heading], color: c.text, fontWeight: "650" },
  { tag: [t.link, t.url], color: c.fn, textDecoration: "underline" },
  { tag: [t.invalid], color: c.err },
  { tag: [t.operator, t.punctuation], color: c.muted },
]);

export const apexEditorTheme = {
  dark: [view(true), syntaxHighlighting(highlight)],
  light: [view(false), syntaxHighlighting(highlight)],
};
