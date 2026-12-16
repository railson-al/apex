import { useSyncExternalStore } from "react";
import { AGENTS, type AgentKind, type RunOptions } from "./protocol";

export interface Favorite { agent: AgentKind; model: string; label: string }

/**
 * Preferências desta máquina (aparência, editor, terminal, atalhos de escolha).
 * O que o daemon precisa saber fica em `Settings`, não aqui.
 */
export interface Prefs {
  startView: "last" | "home" | "tasks";
  sendKey: "enter" | "ctrl-enter";
  textSize: "small" | "normal" | "large";
  reduceMotion: boolean;
  editorFontSize: number;
  editorWrap: boolean;
  editorLineNumbers: boolean;
  termFontSize: number;
  termCursorBlink: boolean;
  termScrollback: number;
  /** Opções iniciais de uma thread, por agente. */
  agentDefaults: Partial<Record<AgentKind, RunOptions>>;
  favorites: Favorite[];
}

export const DEFAULT_PREFS: Prefs = {
  startView: "last", sendKey: "enter", textSize: "normal", reduceMotion: false,
  editorFontSize: 13, editorWrap: false, editorLineNumbers: true,
  termFontSize: 12.5, termCursorBlink: true, termScrollback: 5000,
  agentDefaults: {}, favorites: [],
};

/** Limites dos campos numéricos. */
export const PREF_RANGE = {
  editorFontSize: [10, 24], termFontSize: [9, 24], termScrollback: [500, 50_000],
} as const;

const KEY = "apex.prefs";
const listeners = new Set<() => void>();
let cache: { raw: string | null; prefs: Prefs } | null = null;

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Completa com os padrões e ignora o que veio malformado. */
function parse(raw: string | null): Prefs {
  let v: unknown;
  try { v = JSON.parse(raw ?? "{}"); } catch { v = {}; }
  if (!isObject(v)) return DEFAULT_PREFS;
  const p = { ...DEFAULT_PREFS };
  const oneOf = <K extends "startView" | "sendKey" | "textSize">(k: K, all: Prefs[K][]) => {
    if (all.includes(v[k] as Prefs[K])) p[k] = v[k] as Prefs[K];
  };
  oneOf("startView", ["last", "home", "tasks"]);
  oneOf("sendKey", ["enter", "ctrl-enter"]);
  oneOf("textSize", ["small", "normal", "large"]);
  for (const k of ["reduceMotion", "editorWrap", "editorLineNumbers", "termCursorBlink"] as const) {
    if (typeof v[k] === "boolean") p[k] = v[k];
  }
  for (const k of ["editorFontSize", "termFontSize", "termScrollback"] as const) {
    const n = v[k];
    if (typeof n === "number" && n >= PREF_RANGE[k][0] && n <= PREF_RANGE[k][1]) p[k] = n;
  }
  if (isObject(v.agentDefaults)) {
    p.agentDefaults = Object.fromEntries(Object.entries(v.agentDefaults).filter(([a, o]) => AGENTS.includes(a as AgentKind) && isObject(o)));
  }
  if (Array.isArray(v.favorites)) {
    p.favorites = v.favorites.filter((f): f is Favorite =>
      isObject(f) && AGENTS.includes(f.agent as AgentKind) && typeof f.model === "string" && typeof f.label === "string");
  }
  return p;
}

/** Mesmo objeto enquanto o valor guardado não muda (exigência de `useSyncExternalStore`). */
export function getPrefs(): Prefs {
  let raw: string | null = null;
  try { raw = localStorage.getItem(KEY); } catch { return cache?.prefs ?? DEFAULT_PREFS; }
  if (!cache || cache.raw !== raw) cache = { raw, prefs: parse(raw) };
  return cache.prefs;
}

export function setPrefs(patch: Partial<Prefs>) {
  const prefs = { ...getPrefs(), ...patch };
  const raw = JSON.stringify(prefs);
  try { localStorage.setItem(KEY, raw); } catch { /* sem storage: só nesta sessão */ }
  cache = { raw, prefs };
  applyPrefs();
  listeners.forEach((l) => l());
}

/** Volta tudo ao padrão, menos os favoritos e os padrões por agente. */
export function resetPrefs() {
  const { agentDefaults, favorites } = getPrefs();
  setPrefs({ ...DEFAULT_PREFS, agentDefaults, favorites });
}

export function usePrefs(): Prefs {
  return useSyncExternalStore((l) => { listeners.add(l); return () => listeners.delete(l); }, getPrefs);
}

/** Leva à raiz do documento o que é resolvido em CSS. */
export function applyPrefs() {
  const p = getPrefs();
  document.documentElement.dataset.text = p.textSize;
  document.documentElement.dataset.motion = p.reduceMotion ? "reduced" : "full";
}

export const isFavorite = (p: Prefs, agent: AgentKind, model: string) => p.favorites.some((f) => f.agent === agent && f.model === model);

export function toggleFavorite(f: Favorite) {
  const p = getPrefs();
  setPrefs({
    favorites: isFavorite(p, f.agent, f.model)
      ? p.favorites.filter((x) => x.agent !== f.agent || x.model !== f.model)
      : [...p.favorites, f],
  });
}
