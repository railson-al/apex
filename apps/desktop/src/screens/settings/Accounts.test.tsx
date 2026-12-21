import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../../api";
import { createDemoBackend, type DemoBackend } from "../../api/demo";
import { nav } from "../../nav";
import { getStore, initStore } from "../../store";
import type { Account, CoreEvent } from "../../types";
import { Toaster } from "../../components/Toast";
import { SettingsScreen } from "./SettingsScreen";

vi.mock("./native", () => ({ pickFile: async () => "/opt/gh", pickSavePath: async () => "/tmp/x.json", appVersion: async () => "0.1.0", openLogsFolder: async () => {} }));

let demo: DemoBackend;
async function open() {
  demo = createDemoBackend({ now: 1_700_000_000_000 });
  setBackend(demo);
  await initStore(demo).start();
  nav.openSettings("providers");
  render(<><SettingsScreen /><Toaster /></>);
  await act(async () => {});
}
afterEach(() => { cleanup(); demo.dispose(); vi.restoreAllMocks(); });

const emit = (e: CoreEvent) => act(() => getStore().apply(e));
const account = (id: string): Account => {
  const a = getStore().accounts.find((x) => x.id === id);
  if (!a) throw new Error(`no account ${id}`);
  return a;
};
const btn = (name: string | RegExp) => screen.getByRole("button", { name });
const LINK = "https://example.com/oauth?code=one-time-secret";

describe("account identity in the providers tab", () => {
  it("shows the nickname, color mark, e-mail, plan and how it connects", async () => {
    await open();
    const row = screen.getByText("Trabalho").closest(".acct") as HTMLElement;
    expect(within(row).getByText("ana.souza@example.org")).toBeTruthy();
    expect(within(row).getByText("Max")).toBeTruthy(); // "max" proper-cased
    expect(within(row).getByText(/Assinatura, pelo Claude Code/)).toBeTruthy();
    const mark = row.querySelector(".acct-mark");
    expect(mark?.getAttribute("data-color")).toBe("purple");
    expect(mark?.getAttribute("aria-hidden")).toBe("true"); // never the only signal: the nickname is beside it
  });

  it("keeps the e-mail readable when it does not fit: it truncates and the full address is in the title", async () => {
    await open();
    const long = "a-very-long-address-that-will-not-fit-in-a-narrow-window@example.com";
    emit({ type: "account", account: { ...account("cp"), email: long } });
    const mail = screen.getByText(long);
    expect(mail.getAttribute("title")).toBe(long);
    expect(mail.className).toContain("ell");
  });

  it("shows a plan the app does not know as the provider said it, and nothing for an account without identity", async () => {
    await open();
    emit({ type: "account", account: { ...account("cp"), plan: "team-v2", email: null, color: null } });
    const row = screen.getAllByText("Pessoal", { selector: ".acct .lbl" })[0]?.closest(".acct") as HTMLElement; // Claude comes first
    expect(within(row).getByText("team-v2")).toBeTruthy();
    expect(row.querySelector(".acct-mark")).toBeNull();
    // An API-key account the program gave nothing for shows no e-mail and no plan.
    const key = screen.getAllByText("Chave de API", { selector: ".acct .lbl" })[0]?.closest(".acct") as HTMLElement;
    expect(key.querySelector(".acct-plan")).toBeNull();
    expect(within(key).getByText("Cobrada por uso")).toBeTruthy();
  });
});

describe("editing an account", () => {
  const openEdit = (name = "Editar Claude, Pessoal") => {
    fireEvent.click(btn(name));
    return screen.getByRole("dialog", { name: "Editar conta do Claude" });
  };

  it("offers a radio group of named colors plus no color, and saves the trimmed nickname and the color", async () => {
    await open();
    const save = vi.spyOn(demo, "updateAccount");
    const dialog = openEdit();
    const group = within(dialog).getByRole("radiogroup", { name: "Cor" });
    const names = within(group).getAllByRole("radio").map((r) => r.closest("label")?.textContent);
    expect(names).toEqual(["Sem cor", "Vermelho", "Laranja", "Amarelo", "Verde", "Verde-água", "Azul", "Roxo", "Rosa"]);
    expect((within(group).getByRole("radio", { name: "Verde-água" }) as HTMLInputElement).checked).toBe(true); // the current color
    fireEvent.change(within(dialog).getByLabelText("Apelido"), { target: { value: "  Casa  " } });
    fireEvent.click(within(group).getByRole("radio", { name: "Roxo" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("cp", "Casa", "purple"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(account("cp")).toMatchObject({ name: "Casa", color: "purple" });
    expect(screen.getByText("Casa", { selector: ".acct .lbl" })).toBeTruthy();
  });

  it("sends null for no color, and will not save an empty nickname", async () => {
    await open();
    const save = vi.spyOn(demo, "updateAccount");
    const dialog = openEdit();
    const saveBtn = within(dialog).getByRole("button", { name: "Salvar" }) as HTMLButtonElement;
    fireEvent.change(within(dialog).getByLabelText("Apelido"), { target: { value: "   " } });
    expect(saveBtn.disabled).toBe(true);
    fireEvent.change(within(dialog).getByLabelText("Apelido"), { target: { value: "Pessoal" } });
    fireEvent.click(within(dialog).getByRole("radio", { name: "Sem cor" }));
    fireEvent.click(saveBtn);
    await waitFor(() => expect(save).toHaveBeenCalledWith("cp", "Pessoal", null));
    await waitFor(() => expect(account("cp").color).toBeNull());
  });

  it("limits the nickname to 60 characters and shows the engine's refusal", async () => {
    await open();
    const dialog = openEdit();
    expect((within(dialog).getByLabelText("Apelido") as HTMLInputElement).maxLength).toBe(60);
    vi.spyOn(demo, "updateAccount").mockRejectedValueOnce(new Error("invalid: the account name cannot be empty"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Salvar" }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("cannot be empty");
    expect(screen.getByRole("dialog", { name: "Editar conta do Claude" })).toBeTruthy(); // stays open
  });

  it("the disconnect dialog names the account with its mark and e-mail", async () => {
    await open();
    fireEvent.click(btn("Desconectar Claude, Trabalho"));
    const dialog = screen.getByRole("dialog", { name: "Desconectar Claude, Trabalho?" });
    expect(dialog.querySelector(".acct-mark")?.getAttribute("data-color")).toBe("purple");
    expect(within(dialog).getByText("ana.souza@example.org")).toBeTruthy();
  });
});

describe("a login that waits for the user", () => {
  const waiting = () => emit({ type: "account", account: { ...account("cp"), state: { type: "disconnected" } } });

  it("offers to open or copy the link, which is only in memory", async () => {
    await open();
    waiting();
    expect(screen.queryByText("O navegador não abriu?")).toBeNull(); // no link yet
    emit({ type: "login_link", account_id: "cp", url: LINK });
    expect(screen.getByText("O navegador não abriu?")).toBeTruthy();
    expect(document.body.innerHTML).not.toContain("one-time-secret"); // never rendered as text or href

    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    fireEvent.click(btn("Abrir o link de login de Claude, Pessoal"));
    expect(opened).toHaveBeenCalledWith(LINK, "_blank", "noopener,noreferrer");

    const write = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    fireEvent.click(btn("Copiar o link de login de Claude, Pessoal"));
    expect(write).toHaveBeenCalledWith(LINK);
    expect(await screen.findByText("Link copiado")).toBeTruthy();
    expect(localStorage.length + sessionStorage.length).toBe(0);
  });

  it("only opens http and https, whatever arrives", async () => {
    await open();
    waiting();
    emit({ type: "login_link", account_id: "cp", url: "javascript:alert(1)" });
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    fireEvent.click(btn("Abrir o link de login de Claude, Pessoal"));
    expect(opened).not.toHaveBeenCalled();
  });

  it("drops the link when the account leaves the waiting state", async () => {
    await open();
    waiting();
    emit({ type: "login_link", account_id: "cp", url: LINK });
    expect(getStore().loginLink("cp")).toBe(LINK);
    emit({ type: "account", account: { ...account("cp"), state: { type: "ready" } } });
    expect(getStore().loginLink("cp")).toBeNull();
    expect(screen.queryByText("O navegador não abriu?")).toBeNull();
    // A later wait does not bring the old link back.
    waiting();
    expect(screen.queryByText("O navegador não abriu?")).toBeNull();
  });

  it("drops the link when the account is removed or the snapshot says it is not waiting", async () => {
    await open();
    waiting();
    emit({ type: "login_link", account_id: "cp", url: LINK });
    emit({ type: "account_removed", account_id: "cp" });
    expect(getStore().loginLink("cp")).toBeNull();
    emit({ type: "account", account: { ...account("ct"), state: { type: "disconnected" } } });
    emit({ type: "login_link", account_id: "ct", url: LINK });
    await act(async () => { await getStore().backend.snapshot().then(() => getStore().apply({ type: "reload" })); });
    expect(getStore().loginLink("ct")).toBeNull(); // the demo's ct is ready again
  });
});

describe("a login that failed", () => {
  const failed = (reason: "timed_out" | "program_missing" | "refused" | "failed", id = "new1") => {
    emit({ type: "login_failed", account_id: id, provider: "claude", name: "Cliente", reason });
  };

  it("stays on screen with the reason, even though the new account is gone", async () => {
    await open();
    emit({ type: "account_removed", account_id: "new1" });
    failed("timed_out");
    const notice = screen.getByRole("alert");
    expect(within(notice).getByText("Login não concluído: Claude, Cliente")).toBeTruthy();
    expect(within(notice).getByText("Ninguém concluiu o login a tempo, então ele foi encerrado.")).toBeTruthy();
    // Moving through the app and back does not lose it.
    cleanup();
    render(<SettingsScreen />);
    expect(screen.getByRole("alert")).toBeTruthy();
  });

  it("explains each reason in its own words", async () => {
    await open();
    for (const [reason, text] of [
      ["program_missing", /Claude Code não foi encontrado/],
      ["refused", /terminou sem entrar na conta/],
      ["failed", /Confira se o Claude Code abre/],
    ] as const) {
      failed(reason);
      expect(screen.getByRole("alert").textContent).toMatch(text);
    }
  });

  it("offers to try again: a new account signs in again with the same name", async () => {
    await open();
    const connect = vi.spyOn(demo, "connectAccount");
    failed("refused");
    fireEvent.click(btn("Tentar o login de novo: Claude, Cliente"));
    expect(connect).toHaveBeenCalledWith("claude", "subscription", "Cliente");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("an account that is still there signs in again with its own login", async () => {
    await open();
    const login = vi.spyOn(demo, "loginAccount");
    emit({ type: "account", account: { ...account("cp"), state: { type: "disconnected" } } });
    emit({ type: "login_failed", account_id: "cp", provider: "claude", name: "Pessoal", reason: "refused" });
    expect(screen.getByText("O login não foi concluído")).toBeTruthy(); // the row says it too, not "waiting"
    expect(screen.queryByText("Esperando o login no navegador")).toBeNull();
    fireEvent.click(btn("Tentar o login de novo: Claude, Pessoal"));
    expect(login).toHaveBeenCalledWith("cp");
  });

  it("can be dismissed, and a login that works clears it", async () => {
    await open();
    failed("failed");
    fireEvent.click(btn("Fechar o aviso de login de Claude, Cliente"));
    expect(screen.queryByRole("alert")).toBeNull();
    emit({ type: "account", account: { ...account("cp"), state: { type: "disconnected" } } });
    emit({ type: "login_failed", account_id: "cp", provider: "claude", name: "Pessoal", reason: "refused" });
    expect(screen.getByRole("alert")).toBeTruthy();
    emit({ type: "account", account: { ...account("cp"), state: { type: "ready" } } });
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
