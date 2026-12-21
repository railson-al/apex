import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../api";
import type { Backend } from "../api";
import { nav } from "../nav";
import { initStore } from "../store";
import { fakeBackend } from "../test/fakeBackend";
import type { Account, AccountUsage, ProgramStatus } from "../types";
import { FootActions } from "./FootActions";
import { CRITICAL, HIGH, levelOf, resetText } from "./UsageDialog";
import { translate } from "../i18n";

afterEach(cleanup);

const WINDOWS: AccountUsage["windows"] = [
  { kind: { type: "five_hours" }, usedPercent: 78, resetsAt: Date.now() + 3_600_000 },
  { kind: { type: "week" }, usedPercent: 93, resetsAt: Date.now() + 4 * 86_400_000 },
  { kind: { type: "week_of_model", name: "Fable" }, usedPercent: 10, resetsAt: null },
];
const usageOf = (windows = WINDOWS): AccountUsage => ({ windows, readAt: Date.now() });
const deferred = <T,>() => {
  let resolve!: (v: T) => void;
  let reject!: (e: Error) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
};

async function mount(over: Parameters<typeof fakeBackend>[0] = {}) {
  const fake = fakeBackend(over);
  setBackend(fake.backend);
  await initStore(fake.backend).start();
  render(<FootActions />);
  return fake;
}
const button = (name: string | RegExp) => screen.getByRole("button", { name });
/** The demo's accounts, all idle, so an update is allowed. */
const idle = (fake: Awaited<ReturnType<typeof mount>>) =>
  act(async () => {
    for (const a of (await fake.backend.snapshot()).accounts) fake.emit({ type: "account", account: { ...a, inUse: 0 } satisfies Account });
  });

describe("the foot of the sidebar", () => {
  it("has a gear, a usage and an update button, each named, and the gear opens the settings", async () => {
    await mount();
    for (const name of ["Configurações", "Uso das assinaturas", "Atualizações"]) {
      const b = button(name);
      expect(b.getAttribute("title")).toBe(name);
      expect(b.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    }
    fireEvent.click(button("Configurações"));
    expect(nav.get().screen).toBe("settings");
    nav.openThreads();
  });

  it("opens each window from its button and gives focus back when it closes", async () => {
    await mount();
    const usage = button("Uso das assinaturas");
    usage.focus();
    fireEvent.click(usage);
    expect(screen.getByRole("dialog", { name: "Uso das assinaturas" })).toBeTruthy();
    expect(usage.getAttribute("aria-expanded")).toBe("true");
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(usage);
    fireEvent.click(button("Atualizações"));
    expect(screen.getByRole("dialog", { name: "Atualizações" })).toBeTruthy();
  });
});

describe("usage of the subscriptions", () => {
  it("asks only the subscription accounts that are logged in, and tells keys apart without asking", async () => {
    const accountUsage = vi.fn<Backend["accountUsage"]>(async () => usageOf());
    await mount({ accountUsage });
    fireEvent.click(button("Uso das assinaturas"));
    await screen.findAllByRole("progressbar", { name: /Claude, Trabalho/ });
    expect(accountUsage.mock.calls.map((c) => c[0]).sort()).toEqual(["cp", "ct", "gp"]);
    const key = screen.getByRole("region", { name: "Claude, Chave de API" });
    expect(within(key).getByText(/cobrado pelo provedor/)).toBeTruthy();
    expect(within(key).queryByRole("progressbar")).toBeNull();
  });

  it("draws a bar per window with aria values, and says the level in words", async () => {
    await mount({ accountUsage: async () => usageOf() });
    fireEvent.click(button("Uso das assinaturas"));
    const work = await screen.findByRole("region", { name: "Claude, Trabalho" });
    const bars = await within(work).findAllByRole("progressbar");
    expect(bars.map((b) => b.getAttribute("aria-valuenow"))).toEqual(["78", "93", "10"]);
    expect(bars.map((b) => b.getAttribute("data-level"))).toEqual(["high", "critical", "normal"]);
    for (const b of bars) {
      expect(b.getAttribute("aria-valuemin")).toBe("0");
      expect(b.getAttribute("aria-valuemax")).toBe("100");
      expect(b.getAttribute("aria-valuetext")).toMatch(/usado/);
    }
    expect(bars[0]?.getAttribute("aria-label")).toBe("Últimas 5 horas, Claude, Trabalho");
    expect(within(work).getByText("Semana, Fable")).toBeTruthy();
    // Never color alone.
    expect(within(work).getByText("Uso alto")).toBeTruthy();
    expect(within(work).getByText("Quase no limite")).toBeTruthy();
    expect(within(work).getByText("Max")).toBeTruthy();
  });

  it("does not make one account wait for another, and a failure has its own retry", async () => {
    const slow = deferred<AccountUsage>();
    const calls = new Map<string, number>();
    const accountUsage: Backend["accountUsage"] = (id) => {
      calls.set(id, (calls.get(id) ?? 0) + 1);
      if (id === "ct") return slow.promise;
      if (id === "gp") return calls.get(id) === 1 ? Promise.reject(new Error("the program did not answer")) : Promise.resolve(usageOf());
      return Promise.resolve(usageOf([{ kind: { type: "five_hours" }, usedPercent: 5, resetsAt: null }]));
    };
    await mount({ accountUsage });
    fireEvent.click(button("Uso das assinaturas"));
    const personal = await screen.findByRole("region", { name: "Claude, Pessoal" });
    await within(personal).findByRole("progressbar");
    const slowBlock = screen.getByRole("region", { name: "Claude, Trabalho" });
    expect(within(slowBlock).getByText("Lendo o uso…")).toBeTruthy();
    const failed = screen.getByRole("region", { name: "ChatGPT, Pessoal" });
    await within(failed).findByText(/the program did not answer/);
    expect(within(failed).getByRole("alert")).toBeTruthy();
    // Retrying one account asks only it.
    fireEvent.click(within(failed).getByRole("button", { name: "Tentar de novo" }));
    await within(failed).findAllByRole("progressbar");
    expect(calls.get("cp")).toBe(1);
    expect(calls.get("ct")).toBe(1);
    act(() => slow.resolve(usageOf()));
    await within(slowBlock).findAllByRole("progressbar");
  });

  it("says when the program does not say, and refreshes only on demand", async () => {
    const accountUsage = vi.fn<Backend["accountUsage"]>(async () => usageOf([]));
    await mount({ accountUsage });
    fireEvent.click(button("Uso das assinaturas"));
    const personal = await screen.findByRole("region", { name: "Claude, Pessoal" });
    await within(personal).findByText(/não informa quanto/);
    expect(accountUsage).toHaveBeenCalledTimes(3);
    await waitFor(() => expect((button("Atualizar") as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button("Atualizar"));
    await waitFor(() => expect(accountUsage).toHaveBeenCalledTimes(6));
  });

  it("drops an answer that comes after the window closed", async () => {
    const late = deferred<AccountUsage>();
    const accountUsage = vi.fn<Backend["accountUsage"]>(() => late.promise);
    await mount({ accountUsage });
    fireEvent.click(button("Uso das assinaturas"));
    await waitFor(() => expect(accountUsage).toHaveBeenCalled());
    fireEvent.click(button("Fechar"));
    expect(screen.queryByRole("dialog")).toBeNull();
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    await act(async () => late.resolve(usageOf()));
    expect(screen.queryByRole("progressbar")).toBeNull();
    // Opening again asks again, and shows its own answer.
    accountUsage.mockImplementation(async () => usageOf([{ kind: { type: "five_hours" }, usedPercent: 7, resetsAt: null }]));
    fireEvent.click(button("Uso das assinaturas"));
    const bars = await screen.findAllByRole("progressbar", { name: /Claude, Pessoal/ });
    expect(bars[0]?.getAttribute("aria-valuenow")).toBe("7");
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });
});

describe("when the window comes back", () => {
  const t = (key: Parameters<typeof translate>[1], params?: Record<string, string | number>) => translate("pt-BR", key, params);
  const noon = new Date(2026, 11, 21, 12, 0).getTime();
  const at = (days: number, hour: number, minute = 0) => new Date(2026, 11, 21 + days, hour, minute).getTime();

  it("names the hour, then tomorrow, then the days", () => {
    expect(resetText(t, "pt-BR", at(0, 17, 40), noon)).toBe("Volta às 17:40");
    expect(resetText(t, "pt-BR", at(1, 2, 10), at(0, 23, 0))).toBe("Volta amanhã às 02:10");
    expect(resetText(t, "pt-BR", at(3, 12), noon)).toBe("Volta em 3 dias");
    expect(resetText(t, "pt-BR", at(1, 12), noon)).toBe("Volta em 1 dia");
    expect(resetText(t, "pt-BR", noon - 1, noon)).toMatch(/já reiniciou/);
    expect(resetText(t, "pt-BR", null, noon)).toMatch(/Sem hora/);
    expect(resetText((k, p) => translate("en", k, p), "en", at(0, 17, 40), noon)).toMatch(/^Resets at 5:40/);
  });

  it("turns amber at 75% and red at 90%", () => {
    expect([HIGH, CRITICAL]).toEqual([75, 90]);
    expect([0, 74.9, 75, 89.9, 90, 100].map(levelOf)).toEqual(["normal", "normal", "high", "high", "critical", "critical"]);
  });
});

describe("updates", () => {
  const programs = (path: string | null): ProgramStatus[] => [
    { name: "claude", path, version: path ? "2.1.0 (Claude Code)" : null },
    { name: "codex", path: "/usr/bin/codex", version: "codex-cli 0.9.0" },
  ];

  it("shows each program with its version and runs the updater of the one asked", async () => {
    const updateProgram = vi.fn<Backend["updateProgram"]>(async () => ({ before: "2.1.0 (Claude Code)", after: "2.1.353 (Claude Code)" }));
    const fake = await mount({ updateProgram });
    await idle(fake);
    fireEvent.click(button("Atualizações"));
    const claude = screen.getByRole("region", { name: "Claude Code" });
    expect(within(claude).getByText("Versão instalada: 2.1.0 (Claude Code)")).toBeTruthy();
    expect(within(claude).getByText("Instala a versão nova, se houver.")).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Codex" })).getByText("Versão instalada: codex-cli 0.9.0")).toBeTruthy();
    fireEvent.click(within(claude).getByRole("button", { name: "Verificar e atualizar" }));
    expect(updateProgram).toHaveBeenCalledWith("claude");
    expect(within(claude).getByText("Verificando e instalando…")).toBeTruthy();
    expect((within(claude).getByRole("button", { name: "Verificar e atualizar" }) as HTMLButtonElement).disabled).toBe(true);
    await within(claude).findByText("Atualizado de 2.1.0 (Claude Code) para 2.1.353 (Claude Code).");
    expect(updateProgram).toHaveBeenCalledTimes(1);
  });

  it("says when it is already on the newest version, and when the update fails", async () => {
    const updateProgram = vi
      .fn<Backend["updateProgram"]>()
      .mockResolvedValueOnce({ before: "0.9.0", after: "0.9.0" })
      .mockRejectedValueOnce(new Error("update failed: could not reach the server"));
    const fake = await mount({ updateProgram });
    await idle(fake);
    fireEvent.click(button("Atualizações"));
    const codex = screen.getByRole("region", { name: "Codex" });
    fireEvent.click(within(codex).getByRole("button", { name: "Verificar e atualizar" }));
    await within(codex).findByText("Já está na versão mais nova (0.9.0).");
    fireEvent.click(within(codex).getByRole("button", { name: "Verificar e atualizar" }));
    await within(codex).findByText(/A atualização falhou: update failed: could not reach the server/);
    expect((within(codex).getByRole("button", { name: "Verificar e atualizar" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("does not offer an update while agents of the provider work, nor for a program that is missing", async () => {
    const updateProgram = vi.fn<Backend["updateProgram"]>();
    const fake = await mount({ updateProgram, snapshot: async () => ({ ...(await fakeBackend().backend.snapshot()), programs: programs(null) }) });
    fireEvent.click(button("Atualizações"));
    const claude = screen.getByRole("region", { name: "Claude Code" });
    expect(within(claude).getByText(/Não instalado/)).toBeTruthy();
    expect((within(claude).getByRole("button", { name: "Verificar e atualizar" }) as HTMLButtonElement).disabled).toBe(true);
    // Codex is installed, and the demo's ChatGPT subscription has an agent working.
    const codex = screen.getByRole("region", { name: "Codex" });
    expect(within(codex).getByText(/agentes do ChatGPT trabalhando/)).toBeTruthy();
    expect((within(codex).getByRole("button", { name: "Verificar e atualizar" }) as HTMLButtonElement).disabled).toBe(true);
    await idle(fake);
    await waitFor(() => expect((within(codex).getByRole("button", { name: "Verificar e atualizar" }) as HTMLButtonElement).disabled).toBe(false));
    expect(updateProgram).not.toHaveBeenCalled();
  });

  it("refreshes the model list for every account and says how many it asked", async () => {
    const refreshModels = vi.fn<Backend["refreshModels"]>(async () => {});
    await mount({ refreshModels });
    fireEvent.click(button("Atualizações"));
    fireEvent.click(button("Atualizar a lista de modelos"));
    expect(refreshModels).toHaveBeenCalledWith(null);
    await screen.findByText("Lista de modelos atualizada em 5 contas.");
    refreshModels.mockRejectedValueOnce(new Error("busy"));
    fireEvent.click(button("Atualizar a lista de modelos"));
    await screen.findByText("Não foi possível atualizar os modelos: busy");
  });

  it("drops a result that comes after the window closed", async () => {
    const pending = deferred<{ before: string | null; after: string | null }>();
    const fake = await mount({ updateProgram: () => pending.promise });
    await idle(fake);
    fireEvent.click(button("Atualizações"));
    fireEvent.click(within(screen.getByRole("region", { name: "Claude Code" })).getByRole("button", { name: "Verificar e atualizar" }));
    fireEvent.click(button("Fechar"));
    await act(async () => pending.resolve({ before: "1", after: "2" }));
    fireEvent.click(button("Atualizações"));
    expect(screen.queryByText(/Atualizado de/)).toBeNull();
  });
});
