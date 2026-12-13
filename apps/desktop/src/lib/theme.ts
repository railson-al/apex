import { useSyncExternalStore } from "react";

const KEY = "asaf.theme";
const listeners = new Set<() => void>();

const current = () => (document.documentElement.dataset.theme === "light" ? "light" : "dark");

/** Aplica o tema e guarda uma cópia local, usada antes de o daemon responder. */
export function applyTheme(theme: string) {
  document.documentElement.dataset.theme = theme;
  try { localStorage.setItem(KEY, theme); } catch { /* sem storage: o daemon informa ao conectar */ }
  listeners.forEach((l) => l());
}

/** Último tema usado; chamado antes da 1ª renderização para não piscar no tema errado. */
export function restoreTheme() {
  try {
    const t = localStorage.getItem(KEY);
    if (t) document.documentElement.dataset.theme = t;
  } catch { /* sem storage */ }
}

export function useTheme(): "light" | "dark" {
  return useSyncExternalStore((cb) => { listeners.add(cb); return () => listeners.delete(cb); }, current);
}
