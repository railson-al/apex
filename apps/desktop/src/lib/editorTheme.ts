import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";

/** Tema do editor alinhado ao design system (Night · Indigo · Glow · Mist). */
const c = {
  bg: "#171721", panel: "#1c1c28", line: "#20202e", sel: "rgb(82 102 235 / .32)",
  text: "#ededf3", muted: "#8b8ba3", faint: "#5f5f78",
  indigo: "#7d8cf5", glow: "#9cb4e8", warm: "#e8c27c", green: "#7fd1a8", rose: "#ef8a95",
};

const view = EditorView.theme({
  "&": { backgroundColor: c.bg, color: c.text, height: "100%" },
  ".cm-content": { caretColor: c.glow, fontFamily: "var(--font-mono)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: c.glow },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: c.sel },
  ".cm-gutters": { backgroundColor: c.bg, color: c.faint, border: "none" },
  ".cm-activeLine": { backgroundColor: c.line },
  ".cm-activeLineGutter": { backgroundColor: c.line, color: c.muted },
  ".cm-matchingBracket": { backgroundColor: "rgb(156 180 232 / .18)", outline: "none" },
  ".cm-tooltip": { backgroundColor: c.panel, border: "1px solid rgb(237 237 243 / .12)", borderRadius: "10px" },
  ".cm-panels": { backgroundColor: c.panel, color: c.text },
}, { dark: true });

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword], color: c.indigo },
  { tag: [t.string, t.special(t.string), t.regexp], color: c.green },
  { tag: [t.number, t.bool, t.null, t.atom], color: c.warm },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: c.glow },
  { tag: [t.typeName, t.className, t.namespace], color: c.warm },
  { tag: [t.propertyName, t.attributeName], color: "#c7d3f2" },
  { tag: [t.comment, t.lineComment, t.blockComment], color: c.faint, fontStyle: "italic" },
  { tag: [t.heading], color: c.glow, fontWeight: "600" },
  { tag: [t.link, t.url], color: c.glow, textDecoration: "underline" },
  { tag: [t.invalid], color: c.rose },
  { tag: [t.operator, t.punctuation], color: c.muted },
]);

export const asafEditorTheme = [view, syntaxHighlighting(highlight)];
