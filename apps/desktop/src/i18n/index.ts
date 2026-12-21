import { useSyncExternalStore } from "react";
import type { Language } from "../types";
import { en } from "./en";
import { ptBR } from "./pt-BR";
import type { Msg } from "./schema";

export type Locale = "en" | "pt-BR";
export type Key = keyof typeof en;
export type Params = Record<string, string | number>;
export type T = (key: Key, params?: Params) => string;

const catalogs: Record<Locale, Record<Key, Msg>> = { en, "pt-BR": ptBR };

export function resolveLocale(language: Language, system = navigator.language): Locale {
  if (language === "en" || language === "pt-BR") return language;
  return system.toLowerCase().startsWith("pt") ? "pt-BR" : "en";
}

const rules = new Map<Locale, Intl.PluralRules>();
function plural(locale: Locale, count: number): Intl.LDMLPluralRule {
  let rule = rules.get(locale);
  if (!rule) {
    rule = new Intl.PluralRules(locale);
    rules.set(locale, rule);
  }
  return rule.select(count);
}

/** Looks a key up in one locale. `count` in params selects the plural form and is formatted by Intl. */
export function translate(locale: Locale, key: Key, params: Params = {}): string {
  const msg = catalogs[locale][key];
  const count = typeof params.count === "number" ? params.count : null;
  // Exact zero is its own form: CLDR calls 0 "one" in Portuguese, but "0 agentes" is what people write.
  const text = typeof msg === "string" ? msg : ((count === 0 && msg.zero) || (count !== null && msg[plural(locale, count)]) || msg.other);
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => {
    const value = params[name];
    if (value === undefined) return whole;
    return typeof value === "number" ? new Intl.NumberFormat(locale).format(value) : value;
  });
}

const translators: Record<Locale, T> = {
  en: (key, params) => translate("en", key, params),
  "pt-BR": (key, params) => translate("pt-BR", key, params),
};

let current: Locale = resolveLocale("system");
const listeners = new Set<() => void>();

export function setLanguage(language: Language): void {
  const next = resolveLocale(language);
  if (next === current) return;
  current = next;
  document.documentElement.lang = next;
  for (const l of listeners) l();
}

export function getLocale(): Locale {
  return current;
}

/** Translate with the current language. Components should prefer `useT`, which re-renders on change. */
export const t: T = (key, params) => translate(current, key, params);

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

export function useLocale(): Locale {
  return useSyncExternalStore(subscribe, getLocale);
}

export function useT(): T {
  return translators[useLocale()];
}
