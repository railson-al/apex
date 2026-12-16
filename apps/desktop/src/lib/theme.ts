import { useSyncExternalStore } from "react";

const KEY = "apex.theme";
const listeners = new Set<() => void>();

const current = () => (document.documentElement.dataset.theme === "light" ? "light" : "dark");

const systemDark = () => globalThis.matchMedia?.("(prefers-color-scheme: dark)");
let choice = "dark";

function paint() {
  document.documentElement.dataset.theme = choice === "system" ? (systemDark()?.matches === false ? "light" : "dark") : choice;
  listeners.forEach((l) => l());
}
// só importa enquanto a escolha for "acompanhar o sistema"
systemDark()?.addEventListener?.("change", () => { if (choice === "system") paint(); });

/** Aplica o tema ("dark", "light" ou "system") e guarda uma cópia local, usada antes de o daemon responder. */
export function applyTheme(theme: string) {
  choice = theme;
  paint();
  try { localStorage.setItem(KEY, theme); } catch { /* sem storage: o daemon informa ao conectar */ }
}

/** Último tema usado; chamado antes da 1ª renderização para não piscar no tema errado. */
export function restoreTheme() {
  try {
    const t = localStorage.getItem(KEY);
    if (t) { choice = t; paint(); }
  } catch { /* sem storage */ }
}

export function useTheme(): "light" | "dark" {
  return useSyncExternalStore((cb) => { listeners.add(cb); return () => listeners.delete(cb); }, current);
}
