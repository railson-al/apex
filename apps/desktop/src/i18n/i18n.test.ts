import { describe, expect, it } from "vitest";
import type { Activity, ActivityKind, Note, Status } from "../types";
import { type Key, resolveLocale, translate } from ".";
import { accountLabel, accountName, activityText, levelHint, levelName, noteText, planName } from "./describe";
import { accounts as demoAccounts } from "../api/demoData";
import { en } from "./en";
import { formatBytes, formatSeconds } from "./format";
import { ptBR } from "./pt-BR";
import type { Msg } from "./schema";

const placeholders = (m: Msg): string[] =>
  Object.values(typeof m === "string" ? { m } : m).flatMap((s) => [...s.matchAll(/\{(\w+)\}/g)].map((x) => x[1] as string)).sort();
const keys = Object.keys(en) as Key[];
const tEn = (k: Key, p?: Record<string, string | number>) => translate("en", k, p);
const tPt = (k: Key, p?: Record<string, string | number>) => translate("pt-BR", k, p);

describe("i18n completeness", () => {
  it("has the same keys in both languages", () => {
    expect(Object.keys(ptBR).sort()).toEqual([...keys].sort());
  });

  it("uses the same placeholders in both languages and never leaves one empty", () => {
    for (const k of keys) {
      const a = new Set(placeholders(en[k]));
      const b = new Set(placeholders(ptBR[k]));
      expect([k, [...b]]).toEqual([k, [...a]]);
      for (const text of [en[k], ptBR[k]].flatMap((m) => (typeof m === "string" ? [m] : Object.values(m)))) {
        expect(text === "" && !k.startsWith("note.failed")).toBe(false);
      }
    }
  });

  it("keeps stage names in English in both languages", () => {
    for (const k of keys.filter((k) => k.startsWith("stage."))) expect(ptBR[k]).toBe(en[k]);
  });

  it("renders every status, activity kind and note in both languages", () => {
    const statuses: Status[] = ["running", "needs_you", "queued", "done", "failed"];
    for (const s of statuses) {
      expect(tEn(`status.${s}`)).not.toBe(`status.${s}`);
      expect(tPt(`status.${s}`)).not.toBe(tEn(`status.${s}`));
    }
    const kinds: ActivityKind[] = ["read", "search", "edit", "command", "web", "think", "other"];
    for (const kind of kinds) {
      const a: Activity = { kind, target: "x.ts" };
      expect(activityText(tEn, a)).toBeTruthy();
      expect(activityText(tPt, a)).toBeTruthy();
    }
    const notes: Note[] = [
      { type: "write_first_message" }, { type: "starting" }, { type: "working", activity: null },
      { type: "working", activity: { kind: "edit", target: "a.ts" } }, { type: "waiting_permission" }, { type: "plan_ready" },
      { type: "answered" }, { type: "stopped_by_user" }, { type: "interrupted" }, { type: "in_queue", position: 1 },
      { type: "in_queue", position: 2 }, { type: "in_queue", position: 5 },
      { type: "waiting_account", account_id: "cp", resets_at: null }, { type: "waiting_account", account_id: "cp", resets_at: 1_700_000_000_000 },
      { type: "too_many_rounds", rounds: 3 }, { type: "returned_by_review", round: 1 }, { type: "pr_open", number: 184 },
      { type: "pr_merged", number: 181 }, { type: "not_ready", missing: "commit" }, { type: "not_ready", missing: "remote" }, { type: "not_ready", missing: "gh" }, { type: "worktree_kept", path: "/w" }, { type: "failed", message: "boom" },
    ];
    const ctx = { stage: "review", reviewRounds: 1 } as const;
    for (const note of notes) {
      expect(noteText(tEn, "en", note, ctx, []), JSON.stringify(note)).not.toBe("");
      expect(noteText(tPt, "pt-BR", note, ctx, []), JSON.stringify(note)).not.toBe("");
    }
    expect(noteText(tPt, "pt-BR", { type: "none" }, ctx, [])).toBe("");
  });

  it("names the account in the waiting note, and tells two identical nicknames apart by e-mail", () => {
    const [cp, ct] = demoAccounts();
    if (!cp || !ct) throw new Error("fixture");
    const wait = { type: "waiting_account", account_id: "cp", resets_at: null } as const;
    const ctx = { stage: "implementation", reviewRounds: 0 } as const;
    expect(noteText(tPt, "pt-BR", wait, ctx, [cp, ct])).toBe("Espera o Claude (Pessoal) liberar");
    expect(noteText(tEn, "en", wait, ctx, [cp, ct])).toBe("Waiting for Claude (Pessoal) to free up");
    const twin = { ...ct, id: "x", name: "Pessoal", email: "other@example.com" };
    expect(noteText(tPt, "pt-BR", wait, ctx, [cp, twin])).toBe("Espera o Claude (Pessoal, ana@example.com) liberar");
    expect(noteText(tPt, "pt-BR", wait, ctx, [])).toContain("liberar"); // the account is gone: still a sentence, no crash
    expect(accountName([cp, ct], cp)).toBe("Pessoal");
    expect(accountLabel(tPt, [cp, twin], twin)).toBe("Claude, Pessoal, other@example.com");
  });

  it("proper-cases the plans it knows and shows the others as received", () => {
    expect([planName("pro"), planName("MAX"), planName("plus"), planName("enterprise")]).toEqual(["Pro", "Max", "Plus", "Enterprise"]);
    expect(planName("max_20x")).toBe("max_20x");
    expect(planName("Edu-Beta")).toBe("Edu-Beta");
  });

  it("words the stage-less notes after the stage", () => {
    const working = { type: "working", activity: null } as const;
    expect(noteText(tPt, "pt-BR", working, { stage: "planning", reviewRounds: 0 }, [])).toBe("Escrevendo o plano");
    expect(noteText(tPt, "pt-BR", working, { stage: "review", reviewRounds: 1 }, [])).toBe("Revisando, 2ª volta");
    expect(noteText(tEn, "en", working, { stage: null, reviewRounds: 0 }, [])).toBe("Working");
    expect(noteText(tPt, "pt-BR", { type: "in_queue", position: 2 }, { stage: "todo", reviewRounds: 0 }, [])).toBe("Segunda na fila");
  });
});

describe("plural and formatting", () => {
  it("picks the plural form by Intl.PluralRules", () => {
    expect(tPt("board.summary.working", { count: 1 })).toBe("1 agente trabalhando");
    expect(tPt("board.summary.working", { count: 2 })).toBe("2 agentes trabalhando");
    expect(tPt("board.summary.working", { count: 0 })).toBe("0 agentes trabalhando");
    expect(tEn("board.summary.waiting", { count: 1 })).toBe("1 task needs you");
    expect(tEn("board.summary.waiting", { count: 3 })).toBe("3 tasks need you");
    expect(tEn("note.tooManyRounds", { count: 1 })).toBe("Stopped after 1 review round");
    expect(tPt("note.tooManyRounds", { count: 3 })).toBe("Parou após 3 voltas de revisão");
  });

  it("formats numbers with Intl, per locale", () => {
    expect(tPt("board.summary.working", { count: 1234 })).toContain("1.234");
    expect(tEn("board.summary.working", { count: 1234 })).toContain("1,234");
    expect(formatBytes("pt-BR", 1.6e9)).toBe("1,6 GB");
    expect(formatBytes("en", 1.6e9)).toBe("1.6 GB");
    expect(formatBytes("en", 340e6)).toBe("340 MB");
    expect(formatSeconds("en", 240)).toMatch(/4\s?min/);
  });

  it("chooses the language from the setting, 'system' follows the browser", () => {
    expect(resolveLocale("en", "pt-BR")).toBe("en");
    expect(resolveLocale("pt-BR", "en-US")).toBe("pt-BR");
    expect(resolveLocale("system", "pt-PT")).toBe("pt-BR");
    expect(resolveLocale("system", "de-DE")).toBe("en");
  });

  it("names every known reasoning level and shows unknown ones as they are", () => {
    for (const level of ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"]) {
      expect(levelName(tPt, level)).not.toBe(level);
      expect(levelHint(tEn, level)).not.toBe("");
    }
    expect(levelName(tPt, "turbo")).toBe("turbo");
    expect(levelHint(tPt, "turbo")).toBe("");
    expect(levelName(tPt, "level.low")).toBe("level.low");
  });
});
