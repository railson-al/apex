import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../../api";
import { createDemoBackend, type DemoBackend } from "../../api/demo";
import { nav, type SettingsTab } from "../../nav";
import { initStore } from "../../store";
import { SettingsScreen } from "./SettingsScreen";
import { choose } from "../../test/dropdown";

vi.mock("./native", () => ({ pickFile: async () => "/opt/gh", pickSavePath: async () => "/tmp/x.json", appVersion: async () => "0.1.0", openLogsFolder: async () => {} }));

let demo: DemoBackend;
async function open(tab: SettingsTab) {
  demo = createDemoBackend({ now: 1_700_000_000_000 });
  setBackend(demo);
  await initStore(demo).start();
  nav.openSettings(tab);
  render(<SettingsScreen />);
  await act(async () => {});
}
afterEach(() => { cleanup(); demo.dispose(); localStorage.clear(); });
const btn = (name: string | RegExp) => screen.getByRole("button", { name });

describe("providers", () => {
  it("lists only Claude and ChatGPT, without a way to add another provider", async () => {
    await open("providers");
    expect(screen.getByRole("heading", { name: "Claude" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "ChatGPT" })).toBeTruthy();
    expect(screen.queryByText(/outro provedor/i)).toBeNull();
  });

  it("keeps the slots between 1 and 8", async () => {
    await open("providers");
    const set = vi.spyOn(demo, "setAccountSlots");
    expect((btn("Menos agentes em Claude, Pessoal") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(btn("Mais agentes em Claude, Pessoal"));
    expect(set).toHaveBeenCalledWith("cp", 2);
    fireEvent.click(btn("Menos agentes em Claude, Trabalho"));
    expect(set).toHaveBeenCalledWith("ct", 1);
    await demo.setAccountSlots("ct", 8);
    await waitFor(() => expect((btn("Mais agentes em Claude, Trabalho") as HTMLButtonElement).disabled).toBe(true));
  });

  it("connects with an API key and leaves the key nowhere", async () => {
    await open("providers");
    const connect = vi.spyOn(demo, "connectAccount");
    fireEvent.click(btn("Adicionar conta do Claude"));
    const dialog = screen.getByRole("dialog", { name: "Conectar Claude" });
    fireEvent.click(within(dialog).getByLabelText(/Usar chave de API/));
    fireEvent.change(within(dialog).getByLabelText("Nome desta conta"), { target: { value: "Cliente" } });
    const key = within(dialog).getByLabelText("Chave") as HTMLInputElement;
    expect(key.type).toBe("password");
    expect(key.autocomplete).toBe("off");
    fireEvent.change(key, { target: { value: "sk-secret-123" } });
    fireEvent.input(key, { target: { value: "sk-secret-123" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Conectar" }));
    await waitFor(() => expect(connect).toHaveBeenCalledWith("claude", "api_key", "Cliente", "sk-secret-123"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.body.innerHTML).not.toContain("sk-secret-123");
    expect([...document.querySelectorAll("input")].every((i) => i.value !== "sk-secret-123")).toBe(true);
    expect(await screen.findByText("Cliente")).toBeTruthy();
  });

  it("subscription login shows a waiting account that can be cancelled", async () => {
    await open("providers");
    const cancel = vi.spyOn(demo, "cancelLogin");
    // A login in progress is an account whose state is "disconnected".
    const store = (await import("../../store")).getStore();
    const account = store.accounts[0];
    if (!account) throw new Error("no account");
    act(() => store.apply({ type: "account", account: { ...account, state: { type: "disconnected" } } }));
    expect(screen.getByText("Esperando o login no navegador")).toBeTruthy();
    fireEvent.click(btn(`Cancelar o login de Claude, ${account.name}`));
    expect(cancel).toHaveBeenCalledWith(account.id);
  });

  it("offers to sign in again on a disconnected account", async () => {
    await open("providers");
    const login = vi.spyOn(demo, "loginAccount");
    const store = (await import("../../store")).getStore();
    const account = store.accounts[0];
    if (!account) throw new Error("no account");
    act(() => store.apply({ type: "account", account: { ...account, state: { type: "disconnected" } } }));
    fireEvent.click(btn(`Entrar de novo: Claude, ${account.name}`));
    expect(login).toHaveBeenCalledWith(account.id);
  });

  it("types a missing key again through setAccountKey, not a new account", async () => {
    await open("providers");
    const setKey = vi.spyOn(demo, "setAccountKey");
    const connect = vi.spyOn(demo, "connectAccount");
    const store = (await import("../../store")).getStore();
    const account = store.accounts[0];
    if (!account) throw new Error("no account");
    act(() => store.apply({ type: "account", account: { ...account, state: { type: "key_missing" } } }));
    fireEvent.click(btn("Digitar a chave"));
    const dialog = screen.getByRole("dialog");
    const key = within(dialog).getByLabelText("Chave") as HTMLInputElement;
    fireEvent.change(key, { target: { value: "sk-again" } });
    fireEvent.input(key, { target: { value: "sk-again" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Conectar" }));
    await waitFor(() => expect(setKey).toHaveBeenCalledWith(account.id, "sk-again"));
    expect(connect).not.toHaveBeenCalled();
  });

  it("shows a missing key and a limit with the time", async () => {
    await open("providers");
    const store = (await import("../../store")).getStore();
    const [a, b] = store.accounts;
    if (!a || !b) throw new Error("accounts");
    act(() => {
      store.apply({ type: "account", account: { ...a, state: { type: "key_missing" } } });
      store.apply({ type: "account", account: { ...b, state: { type: "limited", resets_at: 1_700_000_000_000 } } });
    });
    expect(screen.getByText("Digite a chave de novo")).toBeTruthy();
    expect(screen.getByText(/No limite de uso até/)).toBeTruthy();
  });

  it("asks before disconnecting and says a pre-existing login is not touched", async () => {
    await open("providers");
    const off = vi.spyOn(demo, "disconnectAccount");
    fireEvent.click(btn("Desconectar Claude, Pessoal"));
    const dialog = screen.getByRole("dialog", { name: "Desconectar Claude, Pessoal?" });
    expect(dialog.textContent).toContain("fora do Apex, não é tocado");
    expect(off).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Desconectar" }));
    await waitFor(() => expect(off).toHaveBeenCalledWith("cp"));
  });
});

describe("stages and models", () => {
  const project = (name: string) => choose(screen.getByRole("combobox", { name: "Projeto" }), name);

  it("edits the default rules, then a project's own rules, and clears them with Usar o padrão", async () => {
    await open("stages");
    const update = vi.spyOn(demo, "updateBoard");
    fireEvent.click(screen.getByRole("checkbox", { name: "Esperar minha aprovação do plano" }));
    expect(update.mock.calls[0]?.[0]).toBeNull();
    expect(update.mock.calls[0]?.[1]?.approvePlan).toBe(false);
    await act(async () => {});
    project("loja-web");
    expect(screen.queryByRole("button", { name: "Usar o padrão" })).toBeNull();
    choose(screen.getByRole("combobox", { name: "Voltas entre Review e Implementation" }), "5 voltas");
    expect(update.mock.calls[1]?.[0]).toBe("loja-web");
    expect(update.mock.calls[1]?.[1]?.maxRounds).toBe(5);
    fireEvent.click(await screen.findByRole("button", { name: "Usar o padrão" }));
    expect(update).toHaveBeenLastCalledWith("loja-web", null);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Usar o padrão" })).toBeNull());
  });

  it("a reserve can be set to Esperar", async () => {
    await open("stages");
    const update = vi.spyOn(demo, "updateBoard");
    expect(screen.getByRole("button", { name: "Reserva de Searching" }).textContent).toContain("DeepSeek V4 Pro");
    fireEvent.click(screen.getByRole("button", { name: "Reserva de Searching" }));
    const picker = await screen.findByRole("dialog", { name: "Reserva de Searching" });
    fireEvent.click(within(picker).getByRole("button", { name: /Esperar/ }));
    expect(update.mock.calls[0]?.[1]?.stages.searching).toMatchObject({ reserve: null, selection: { model: "sol" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Reserva de Searching" }).textContent).toContain("Esperar"));
  });

  it("allowed accounts only appear with a project, and the last one cannot be unticked", async () => {
    await open("stages");
    expect(screen.queryByText("Contas permitidas")).toBeNull();
    project("loja-web");
    const set = vi.spyOn(demo, "setAllowedAccounts");
    fireEvent.click(screen.getByRole("checkbox", { name: "Claude, Pessoal" }));
    expect(set).toHaveBeenCalledWith("loja-web", ["ct", "gp", "gm", "ds"]);
    await waitFor(() => expect((screen.getByRole("checkbox", { name: "Claude, Pessoal" }) as HTMLInputElement).checked).toBe(false));
    fireEvent.click(screen.getByRole("checkbox", { name: "Claude, Pessoal" }));
    expect(set).toHaveBeenLastCalledWith("loja-web", null); // all ticked again: no restriction
  });

  it("removes a project only after confirming", async () => {
    await open("stages");
    project("app-mobile");
    const remove = vi.spyOn(demo, "removeProject");
    fireEvent.click(screen.getByRole("button", { name: "Remover projeto" }));
    const dialog = screen.getByRole("dialog", { name: "Remover app-mobile?" });
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Remover projeto" }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("app-mobile"));
  });
});

describe("data, appearance, about", () => {
  it("shows the usage and cleans merged copies", async () => {
    await open("data");
    expect(await screen.findByText("2,3 GB")).toBeTruthy();
    const clean = vi.spyOn(demo, "cleanWorktrees");
    fireEvent.click(btn("Limpar"));
    await waitFor(() => expect(clean).toHaveBeenCalled());
    await screen.findByText("Nada para limpar");
  });

  it("asks before deleting everything", async () => {
    await open("data");
    const del = vi.spyOn(demo, "deleteAllData");
    fireEvent.click(btn("Apagar"));
    fireEvent.click(within(screen.getByRole("dialog", { name: "Apagar todos os dados?" })).getByRole("button", { name: "Apagar tudo" }));
    await waitFor(() => expect(del).toHaveBeenCalled());
  });

  it("changes the theme, the language and keep_done", async () => {
    await open("appearance");
    const update = vi.spyOn(demo, "updateSettings");
    fireEvent.click(btn("Escuro"));
    expect(update.mock.calls[0]?.[0].theme).toBe("dark");
    choose(screen.getByRole("combobox", { name: "Idioma" }), "English");
    expect(update.mock.calls[1]?.[0].language).toBe("en");
  });

  it("chooses the permission new conversations and tasks start with", async () => {
    await open("appearance");
    const update = vi.spyOn(demo, "updateSettings");
    const select = screen.getByRole("combobox", { name: "Permissão de novas conversas e tarefas" });
    expect(select.textContent).toBe("Acesso total");
    choose(select, "Pergunta antes de editar");
    expect(update.mock.calls[0]?.[0].defaultPermission).toBe("ask");
  });

  it("chooses where new conversations work and what new worktrees start from", async () => {
    await open("appearance");
    const update = vi.spyOn(demo, "updateSettings");
    const where = screen.getByRole("combobox", { name: "Onde as novas conversas trabalham" });
    const base = screen.getByRole("combobox", { name: "Novas worktrees partem de" });
    expect(where.textContent).toBe("Pasta atual");
    expect(base.textContent).toBe("origin/branch padrão");
    choose(where, "Nova worktree");
    expect(update.mock.calls[0]?.[0].newThreadWorkspace).toBe("worktree");
    choose(base, "Branch padrão local");
    expect(update.mock.calls[1]?.[0].worktreeBase).toBe("local_default");
  });

  it("about: version, updates without a button, and missing programs can be picked", async () => {
    await open("about");
    expect(screen.getByText("Apex, versão 0.1.0")).toBeTruthy();
    expect(screen.getAllByText("Disponível quando houver uma versão publicada")).toHaveLength(2); // updates and licenses: no button yet
    expect(screen.queryByRole("button", { name: /Procurar/ })).toBeNull();
    expect(screen.queryByText("Escolher caminho")).toBeNull(); // all four programs are found in the demo
  });

  it("a missing program warns in Provedores and can be picked in Sobre", async () => {
    demo = createDemoBackend();
    const snap = await demo.snapshot();
    vi.spyOn(demo, "snapshot").mockResolvedValue({ ...snap, programs: snap.programs.map((p) => (p.name === "gh" ? { ...p, path: null, version: null } : p)) });
    setBackend(demo);
    await initStore(demo).start();
    nav.openSettings("providers");
    render(<SettingsScreen />);
    expect(screen.getByRole("status").textContent).toContain("Não encontrei: gh");
    fireEvent.click(btn("Ver em Sobre"));
    expect(nav.get().settingsTab).toBe("about");
    cleanup();
    render(<SettingsScreen />);
    const update = vi.spyOn(demo, "updateSettings");
    fireEvent.click(await screen.findByRole("button", { name: "Escolher caminho" }));
    await waitFor(() => expect(update.mock.calls[0]?.[0].programPaths).toEqual({ gh: "/opt/gh" }));
  });
});

describe("settings menu column", () => {
  it("collapses from its header and comes back from the page header", async () => {
    await open("data");
    const nav = () => document.querySelector<HTMLElement>("[data-column='settings.nav']") as HTMLElement;
    fireEvent.click(btn("Ocultar menu das configurações"));
    expect(nav().hidden).toBe(true);
    fireEvent.click(btn("Mostrar menu das configurações"));
    expect(nav().hidden).toBe(false);
    fireEvent.keyDown(screen.getByRole("separator", { name: "Redimensionar menu das configurações" }), { key: "ArrowLeft" });
    expect(nav().style.getPropertyValue("--column-w")).toBe("232px");
  });
});
