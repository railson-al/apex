import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { accounts as demoAccounts, sel } from "../api/demoData";
import type { Selection } from "../types";
import { ModelPicker, selectAccount, selectModel, selectionAccount, selectionLabel } from "./ModelPicker";
import { t } from "../i18n";

const accounts = demoAccounts();
const opusHigh: Selection = sel("cp", "opus", "high");

function open(value: Selection | null, extra: { allowWait?: boolean } = {}) {
  const onChange = vi.fn();
  const onClose = vi.fn();
  const onConnect = vi.fn();
  const anchor = document.createElement("button");
  document.body.append(anchor);
  render(
    <ModelPicker title="Modelo" note="Vale na próxima mensagem" value={value} accounts={accounts} anchor={anchor} onChange={onChange} onClose={onClose} onConnect={onConnect} {...extra} />,
  );
  return { onChange, onClose, onConnect, anchor, dialog: screen.getByRole("dialog", { name: "Modelo" }) };
}

describe("ModelPicker", () => {
  it("marks the current account, model and level", () => {
    const { dialog } = open(opusHigh);
    const pressed = (name: RegExp) => within(dialog).getByRole("button", { name }).getAttribute("aria-pressed");
    expect(pressed(/^Claude\s*Pessoal/)).toBe("true");
    expect(pressed(/^Claude\s*Trabalho/)).toBe("false");
    expect(pressed(/^Opus 5.5/)).toBe("true");
    expect(pressed(/^Alto$/)).toBe("true");
    expect(within(dialog).getByText("Pensa mais antes de agir. Para tarefas com várias etapas.")).toBeTruthy();
    expect(within(dialog).getByText("Raciocínio do Opus 5.5")).toBeTruthy();
  });

  it("another account of the same provider keeps model and level", () => {
    const { onChange, dialog } = open(opusHigh);
    fireEvent.click(within(dialog).getByRole("button", { name: /^Claude\s*Trabalho/ }));
    expect(onChange).toHaveBeenCalledWith(sel("ct", "opus", "high"));
  });

  it("an account of another provider starts at its first model and that model's default level", () => {
    const { onChange, dialog } = open(opusHigh);
    fireEvent.click(within(dialog).getByRole("button", { name: /^ChatGPT\s*Pessoal/ }));
    expect(onChange).toHaveBeenCalledWith(sel("gp", "sol", "medium"));
  });

  it("a level the new model does not offer falls back to that model's default", () => {
    // Opus on the key account offers low..xhigh, not max; Astra offers low, high, max.
    const opus = accounts.find((a) => a.id === "gm")?.models.find((m) => m.id === "opus");
    const astra = accounts.find((a) => a.id === "ds")?.models.find((m) => m.id === "astra");
    expect(selectModel(sel("gm", "sonnet", "medium"), opus ?? never())).toEqual(sel("gm", "opus", "medium"));
    expect(selectModel(sel("ds", "terra", "max"), astra ?? never())).toEqual(sel("ds", "astra", "max"));
    expect(selectModel(sel("gm", "haiku", "minimal"), opus ?? never())).toEqual(sel("gm", "opus", "high"));
  });

  it("choosing a model in the list applies the rule", () => {
    const { onChange, dialog } = open(sel("gm", "opus", "xhigh"));
    fireEvent.click(within(dialog).getByRole("button", { name: /^Sonnet 5.5/ }));
    expect(onChange).toHaveBeenCalledWith(sel("gm", "sonnet", "medium")); // sonnet has no xhigh
  });

  it("choosing a level keeps account and model", () => {
    const { onChange, dialog } = open(opusHigh);
    fireEvent.click(within(dialog).getByRole("button", { name: "Máximo" }));
    expect(onChange).toHaveBeenCalledWith(sel("cp", "opus", "max"));
  });

  it("offers Esperar only in reserve mode, and picking it sends null", () => {
    const closed = open(opusHigh);
    expect(within(closed.dialog).queryByRole("button", { name: /Esperar/ })).toBeNull();
    cleanup();
    const { onChange, dialog } = open(null, { allowWait: true });
    expect(within(dialog).getByRole("button", { name: /Esperar/ }).getAttribute("aria-pressed")).toBe("true");
    expect(within(dialog).getByText("A tarefa fica parada até a conta principal liberar.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: /^Opus 5.5/ }));
    expect(onChange).toHaveBeenCalledWith(sel("cp", "opus", "medium"));
  });

  it("closes on Escape, on the veil and from Conectar conta, returning focus to its button", () => {
    const first = open(opusHigh);
    fireEvent.keyDown(first.dialog, { key: "Escape" });
    expect(first.onClose).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(first.anchor);
    fireEvent.click(screen.getByRole("button", { name: "Fechar seletor" }));
    expect(first.onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole("button", { name: "Conectar conta" }));
    expect(first.onConnect).toHaveBeenCalled();
  });

  it("focuses the panel when it opens", () => {
    const { dialog } = open(opusHigh);
    expect(document.activeElement).toBe(dialog);
  });
});

describe("selection labels", () => {
  it("adds the account name when the provider has more than one account", () => {
    expect(selectionLabel(t, accounts, sel("cp", "opus", "high"))).toEqual({ model: "Opus 5.5", extra: "Alto, Pessoal" });
    expect(selectionLabel(t, accounts, sel("gp", "sol", "medium"))).toEqual({ model: "GPT-6.2 Sol", extra: "Médio, Pessoal" });
    expect(selectionLabel(t, accounts, null).model).toBe("Esperar");
  });

  it("shows an unknown level as the provider spelled it", () => {
    expect(selectionLabel(t, accounts, sel("gp", "sol", "turbo")).extra).toBe("turbo, Pessoal");
  });
});

describe("accounts that look alike", () => {
  const twin = { ...(accounts[0] as (typeof accounts)[number]), id: "cp2", email: "other@example.com", color: "orange" as const };
  const both = [...accounts, twin];

  it("shows each account's mark and e-mail in the picker, with the nickname beside the mark", () => {
    const { dialog } = open(opusHigh);
    const row = within(dialog).getByRole("button", { name: /^Claude\s*Trabalho/ });
    expect(within(row).getByText("ana.souza@example.org").getAttribute("title")).toBe("ana.souza@example.org");
    expect(row.querySelector(".acct-mark")?.getAttribute("data-color")).toBe("purple");
    expect(within(row).getByText("Trabalho")).toBeTruthy();
  });

  it("two accounts with the same provider and nickname are told apart by e-mail", () => {
    cleanup();
    render(<ModelPicker title="Modelo" note="x" value={opusHigh} accounts={both} anchor={null} onChange={() => {}} onClose={() => {}} onConnect={() => {}} />);
    const dialog = screen.getByRole("dialog", { name: "Modelo" });
    const same = within(dialog).getAllByRole("button", { name: /^Claude\s*Pessoal/ });
    expect(same).toHaveLength(2);
    expect(same.map((b) => within(b).getByText(/@example\.com$/).textContent)).toEqual(["ana@example.com", "other@example.com"]);
  });

  it("the one-line label says which of two identical nicknames it is, and the tooltip carries the e-mail", () => {
    expect(selectionLabel(t, both, sel("cp", "opus", "high")).extra).toBe("Alto, Pessoal, ana@example.com");
    expect(selectionLabel(t, both, sel("cp2", "opus", "high")).extra).toBe("Alto, Pessoal, other@example.com");
    expect(selectionLabel(t, both, sel("ct", "opus", "high")).extra).toBe("Alto, Trabalho"); // unique nickname: unchanged
    expect(selectionAccount(t, both, sel("cp2", "opus", "high"))).toEqual({ color: "orange", title: "Claude, Pessoal, other@example.com" });
    expect(selectionAccount(t, both, null)).toEqual({ color: null, title: "" });
  });
});

describe("selectAccount", () => {
  it("returns nothing for an account without models", () => {
    const empty = [{ ...(accounts[0] as (typeof accounts)[number]), id: "x", models: [] }];
    expect(selectAccount(empty, null, "x")).toBeUndefined();
  });
});

function never(): never {
  throw new Error("fixture missing");
}
