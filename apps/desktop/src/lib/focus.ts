/** Elementos alcançáveis por Tab dentro de `root`, na ordem do documento. */
export function tabbables(root: HTMLElement | null): HTMLElement[] {
  if (!root) return [];
  const sel = 'a[href], button, input, select, textarea, [tabindex]';
  return Array.from(root.querySelectorAll<HTMLElement>(sel)).filter(
    (el) => el.tabIndex >= 0 && !(el as HTMLButtonElement).disabled && !el.closest("[hidden]") && el.getAttribute("aria-hidden") !== "true",
  );
}

/**
 * Trata Tab dentro de `root`: devolve `"first"`/`"last"` quando o foco
 * sairia pelo início/fim (o chamador decide prender ou fechar), senão `null`.
 */
export function tabEdge(e: { key: string; shiftKey: boolean }, root: HTMLElement | null): "first" | "last" | null {
  if (e.key !== "Tab") return null;
  const els = tabbables(root);
  if (!els.length) return e.shiftKey ? "first" : "last";
  const i = els.indexOf(document.activeElement as HTMLElement);
  if (e.shiftKey && i <= 0) return "first";
  if (!e.shiftKey && (i === -1 || i === els.length - 1)) return "last";
  return null;
}
