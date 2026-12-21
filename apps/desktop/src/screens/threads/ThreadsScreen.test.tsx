import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../../api";
import { Toaster } from "../../components/Toast";
import { nav } from "../../nav";
import { initStore } from "../../store";
import { createDemoBackend } from "../../api/demo";
import { fakeBackend } from "../../test/fakeBackend";
import type { Item, ItemBody } from "../../types";
import * as md from "./markdown";
import { ThreadsScreen } from "./ThreadsScreen";
import { choose } from "../../test/dropdown";

const pickDirectory = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => pickDirectory(...a) }));
vi.mock("./markdown", async (orig) => {
  const real = await orig<typeof import("./markdown")>();
  return { ...real, parseMarkdown: vi.fn(real.parseMarkdown) };
});

type Fake = ReturnType<typeof fakeBackend>;
/** `live` uses the demo backend itself, whose events reach the store (settings, projects, new threads). */
async function mount(threadId: string, over: Parameters<typeof fakeBackend>[0] & { live?: boolean } = {}): Promise<Fake> {
  const fake = fakeBackend(over);
  if (over.live) fake.backend = createDemoBackend({ now: 1_700_000_000_000 });
  setBackend(fake.backend);
  await initStore(fake.backend).start();
  nav.openThread(threadId);
  render(<><ThreadsScreen /><Toaster /></>);
  await screen.findByRole("heading", { level: 1 });
  return fake;
}
const box = () => screen.getByRole("textbox", { name: "Mensagem" });
const type = (text: string) => fireEvent.change(box(), { target: { value: text } });
const item = (threadId: string, seq: number, body: ItemBody): Item => ({ id: `${threadId}-${seq}`, threadId, seq, createdAt: seq, body });

beforeEach(() => {
  localStorage.clear();
  nav.openThreads();
});
afterEach(() => {
  cleanup();
  Reflect.deleteProperty(globalThis, "isTauri");
  vi.restoreAllMocks();
});

describe("sidebar", () => {
  it("groups by project, hides backlog tasks and marks the open thread", async () => {
    await mount("pix");
    const side = screen.getByRole("complementary");
    expect(within(side).getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual(["loja-web4", "api-pagamentos5", "app-mobile2"]);
    expect(within(side).queryByText("Exportar pedidos em CSV")).toBeNull();
    expect(within(side).getByRole("button", { name: /Checkout com Pix/ }).getAttribute("aria-current")).toBe("true");
  });

  it("persists the grouping in the settings and shows the project under the title", async () => {
    const { backend } = await mount("pix", { live: true });
    const update = vi.spyOn(backend, "updateSettings");
    fireEvent.click(screen.getByRole("button", { name: "Opções de visualização" }));
    fireEvent.click(screen.getByRole("radio", { name: "Status" }));
    expect(update).toHaveBeenCalledWith(expect.objectContaining({ groupBy: "status" }));
    await waitFor(() => expect(within(screen.getByRole("complementary")).getByRole("heading", { name: /Aguarda você/ })).toBeTruthy());
    fireEvent.click(screen.getByRole("checkbox", { name: "Branch" }));
    expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ cardFields: ["branch"] }));
  });
});

describe("conversation", () => {
  it("summarises tool calls and expands them with a real button", async () => {
    await mount("pix");
    const card = await screen.findByRole("button", { name: /Leu 9 arquivos/ });
    expect(card.textContent).toContain("Editou 4 arquivos");
    expect(card.textContent).toContain("+186 \u221222");
    expect(card.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(card);
    expect(card.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("list", { name: "Chamadas" }).querySelectorAll("li").length).toBe(14);
  });

  it("renders Markdown without HTML and without unsafe links", async () => {
    const text = "Veja **isto** e [mau](javascript:alert(1)) e [bom](https://exemplo.dev) <img src=x onerror=alert(1)>\n\n```\nlet a = 1;\n```";
    await mount("pix", { threadItems: async () => [item("pix", 1, { type: "agent", text })] });
    const bold = await screen.findByText("isto");
    expect(bold.tagName).toBe("STRONG");
    expect(screen.getByRole("link", { name: "bom" }).getAttribute("href")).toBe("https://exemplo.dev");
    expect(screen.queryByRole("link", { name: "mau" })).toBeNull();
    expect(document.querySelector("img")).toBeNull();
    expect(document.body.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(document.querySelector("pre code")?.textContent).toBe("let a = 1;");
  });

  it("a text delta re-parses only the message that streams", async () => {
    const { emit } = await mount("pix", { threadItems: async () => [item("pix", 1, { type: "agent", text: "um" }), item("pix", 2, { type: "agent", text: "dois" })] });
    await screen.findByText("dois");
    const parse = vi.mocked(md.parseMarkdown);
    parse.mockClear();
    act(() => emit({ type: "text_delta", thread_id: "pix", item_id: "pix-2", text: " tres" }));
    expect(screen.getByText("dois tres")).toBeTruthy();
    expect(parse).toHaveBeenCalledTimes(1);
    expect(parse).toHaveBeenCalledWith("dois tres");
  });

  it("answers a permission request and collapses it to one line afterwards", async () => {
    const request = { id: "req1", activity: { kind: "command" as const, target: "rm -rf dist" }, detail: "rm -rf dist", decision: null };
    const { backend } = await mount("pix", { threadItems: async () => [item("pix", 1, { type: "permission", request })] });
    const answer = vi.spyOn(backend, "answerPermission");
    expect(await screen.findByText("rm -rf dist", { selector: "pre" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Permitir nesta conversa" }));
    expect(answer).toHaveBeenCalledWith("pix", "req1", "allow_for_session");
  });

  it("a request has a button that switches the conversation to automatic and explains it", async () => {
    const request = { id: "req1", activity: { kind: "command" as const, target: "rm -rf dist" }, detail: "rm -rf dist", decision: null };
    const { backend } = await mount("pix", { threadItems: async () => [item("pix", 1, { type: "permission", request })] });
    const set = vi.spyOn(backend, "setThreadPermission");
    const answer = vi.spyOn(backend, "answerPermission");
    const auto = await screen.findByRole("button", { name: "Modo automático" });
    expect(auto.title).toBe("Não perguntar mais nesta conversa");
    fireEvent.click(auto);
    expect(set).toHaveBeenCalledWith("pix", "full");
    expect(answer).not.toHaveBeenCalled(); // the engine answers what waits
    // A request that stays waiting (a push) must not leave the card locked.
    await waitFor(() => expect((screen.getByRole("button", { name: "Modo automático" }) as HTMLButtonElement).disabled).toBe(false));
  });

  it("shows an answered permission as one line", async () => {
    const request = { id: "req1", activity: { kind: "command" as const, target: "ls" }, detail: "ls", decision: "deny" as const };
    await mount("pix", { threadItems: async () => [item("pix", 1, { type: "permission", request })] });
    expect(await screen.findByText("Negado: Rodando ls")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Negar" })).toBeNull();
  });

  it("approves a plan only while the task waits for it", async () => {
    const { backend } = await mount("filtro");
    const approve = vi.spyOn(backend, "approvePlan");
    fireEvent.click(await screen.findByRole("button", { name: "Aprovar plano" }));
    expect(approve).toHaveBeenCalledWith("filtro");
  });

  it("a task Review stopped shows its card in the conversation, and approving it adds a line saying so", async () => {
    const { backend } = await mount("bancos", { live: true });
    const card = await screen.findByRole("region", { name: "A revisão não aprovou" });
    expect(within(card).getByText("Falta um teste para a renovação do token expirado.")).toBeTruthy();
    expect(within(card).getByRole("region", { name: "Para verificar à mão" })).toBeTruthy();
    const approve = vi.spyOn(backend, "approveReview");
    fireEvent.click(within(card).getByRole("button", { name: "Aprovar mesmo assim" }));
    const ask = await screen.findByRole("dialog", { name: "Aprovar mesmo assim?" });
    fireEvent.click(within(ask).getByRole("button", { name: "Aprovar e abrir o PR" }));
    await waitFor(() => expect(approve).toHaveBeenCalledWith("bancos"));
    expect(await screen.findByText("Você aprovou a tarefa, embora a revisão não tenha aprovado.")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "A revisão não aprovou" })).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Aprovar mesmo assim?" })).toBeNull();
  });

  it("other tasks have no review card", async () => {
    await mount("repasse");
    await screen.findByRole("heading", { level: 1 });
    expect(screen.queryByRole("region", { name: "A revisão não aprovou" })).toBeNull();
  });

  it("a plan change that fails keeps the text and stays a plan change", async () => {
    const { backend } = await mount("filtro");
    const change = vi.spyOn(backend, "requestPlanChange").mockRejectedValueOnce(new Error("o app está fechando"));
    const send = vi.spyOn(backend, "sendMessage");
    fireEvent.click(await screen.findByRole("button", { name: "Pedir mudança" }));
    type("Inclui um teste de carga");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect((box() as HTMLTextAreaElement).value).toBe("Inclui um teste de carga"));
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(change).toHaveBeenCalledTimes(2));
    expect(send).not.toHaveBeenCalled();
  });

  it("'Pedir mudança' focuses the composer and the next message is a plan change", async () => {
    const { backend } = await mount("filtro");
    const change = vi.spyOn(backend, "requestPlanChange");
    const send = vi.spyOn(backend, "sendMessage");
    fireEvent.click(await screen.findByRole("button", { name: "Pedir mudança" }));
    expect(document.activeElement).toBe(box());
    type("Inclui um teste de carga");
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(change).toHaveBeenCalledWith("filtro", "Inclui um teste de carga");
    expect(send).not.toHaveBeenCalled();
  });

  it("disables the plan buttons when the task is not waiting", async () => {
    const plan = { steps: ["Um passo"], files: [], tests: [] };
    await mount("pix", { threadItems: async () => [item("pix", 1, { type: "plan", plan })] });
    expect((await screen.findByRole("button", { name: "Aprovar plano" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("composer", () => {
  it("Enter sends, Shift+Enter and IME composition do not", async () => {
    const { backend } = await mount("pix");
    const send = vi.spyOn(backend, "sendMessage");
    type("olá");
    fireEvent.keyDown(box(), { key: "Enter", shiftKey: true });
    fireEvent.keyDown(box(), { key: "Enter", isComposing: true });
    fireEvent.keyDown(box(), { key: "Enter", keyCode: 229 });
    expect(send).not.toHaveBeenCalled();
    fireEvent.compositionStart(box());
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(send).not.toHaveBeenCalled();
    fireEvent.compositionEnd(box());
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(send).toHaveBeenCalledExactlyOnceWith("pix", "olá");
    expect((box() as HTMLTextAreaElement).value).toBe("");
  });

  it("keeps the text and shows the error when sending fails", async () => {
    const { backend } = await mount("pix");
    vi.spyOn(backend, "sendMessage").mockRejectedValue(new Error("sem conexão"));
    type("tente de novo");
    fireEvent.keyDown(box(), { key: "Enter" });
    await screen.findByText("sem conexão");
    expect((box() as HTMLTextAreaElement).value).toBe("tente de novo");
  });

  it("stops a running thread and offers Retomar for a failed one", async () => {
    const { backend } = await mount("pix");
    const stop = vi.spyOn(backend, "stopThread");
    fireEvent.click(screen.getByRole("button", { name: "Parar" }));
    expect(stop).toHaveBeenCalledWith("pix");
    cleanup();
    const second = await mount("repasse");
    const resume = vi.spyOn(second.backend, "resumeThread");
    expect(screen.queryByRole("button", { name: "Parar" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Retomar" }));
    expect(resume).toHaveBeenCalledWith("repasse");
  });

  it("keeps one draft per thread", async () => {
    await mount("pix");
    type("rascunho do pix");
    fireEvent.click(within(screen.getByRole("complementary")).getByRole("button", { name: /Filtro de preço/ }));
    expect((box() as HTMLTextAreaElement).value).toBe("");
    type("rascunho do filtro");
    fireEvent.click(within(screen.getByRole("complementary")).getByRole("button", { name: /Checkout com Pix/ }));
    expect((box() as HTMLTextAreaElement).value).toBe("rascunho do pix");
  });

  it("saves the permission and the model chip reads the thread's selection", async () => {
    const { backend } = await mount("filtro");
    const set = vi.spyOn(backend, "setThreadPermission");
    choose(screen.getByRole("combobox", { name: "Permissão" }), "Só conversa");
    expect(set).toHaveBeenCalledWith("filtro", "chat_only");
    expect(screen.getByRole("button", { name: "Modelo, conta e raciocínio" }).textContent).toContain("Opus 5.5");
  });

  it("offers full access first, also in a task, to switch back to asking", async () => {
    const { backend } = await mount("filtro");
    const select = screen.getByRole("combobox", { name: "Permissão" });
    fireEvent.click(select);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Acesso total", "Edita sem perguntar", "Pergunta antes de editar", "Só conversa"]);
    fireEvent.click(select);
    const set = vi.spyOn(backend, "setThreadPermission");
    choose(select, "Acesso total");
    expect(set).toHaveBeenCalledWith("filtro", "full");
    choose(select, "Pergunta antes de editar");
    expect(set).toHaveBeenLastCalledWith("filtro", "ask");
  });
});

describe("the model of a task", () => {
  it("says the choice is for the next run of the task, not for the next message", async () => {
    const { backend } = await mount("filtro");
    const set = vi.spyOn(backend, "setThreadSelection");
    fireEvent.click(screen.getByRole("button", { name: "Modelo, conta e raciocínio" }));
    const picker = await screen.findByRole("dialog", { name: "Modelo" });
    expect(within(picker).getByText("Vale na próxima execução desta tarefa")).toBeTruthy();
    fireEvent.click(within(picker).getByRole("button", { name: /^Sonnet 5.5/ }));
    await waitFor(() => expect(set).toHaveBeenCalledWith("filtro", expect.objectContaining({ model: "sonnet" })));
  });
});

describe("stop and resume", () => {
  it("offers Parar to a thread that waits in the queue, and Retomar once the user stopped it", async () => {
    const { backend } = await mount("notif", { live: true }); // queued behind other tasks
    expect(screen.queryByRole("button", { name: "Retomar" })).toBeNull();
    const stop = vi.spyOn(backend, "stopThread");
    fireEvent.click(screen.getByRole("button", { name: "Parar" }));
    expect(stop).toHaveBeenCalledWith("notif");
    // What TaskPanel offers for the same state: a task the user stopped can be resumed.
    expect(await screen.findByRole("button", { name: "Retomar" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Parar" })).toBeNull();
  });
});

describe("new thread", () => {
  it("adds a project, asks for trust, and creates the thread only on the first message", async () => {
    Object.assign(globalThis, { isTauri: true });
    pickDirectory.mockResolvedValue("/home/dev/novo");
    const { backend } = await mount("pix", { live: true });
    const create = vi.spyOn(backend, "createThread");
    const trust = vi.spyOn(backend, "trustProject");
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    expect(screen.getByRole("heading", { level: 2, name: /O que vamos fazer em/ })).toBeTruthy();
    choose(screen.getByRole("combobox", { name: "Projeto" }), /Adicionar projeto/);
    const dialog = await screen.findByRole("dialog", { name: /Confiar em novo/ });
    fireEvent.click(within(dialog).getByRole("button", { name: "Confiar e abrir" }));
    await waitFor(() => expect(trust).toHaveBeenCalled());
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Projeto" }).textContent).toBe("novo"));
    expect(create).not.toHaveBeenCalled();
    type("Primeira mensagem");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0]).toMatchObject({ text: "Primeira mensagem", permission: "full" });
    expect(create.mock.calls[0]?.[0].projectId).not.toBe("loja-web");
  });

  it("starts with the default permission of the settings until the user picks another", async () => {
    const { backend } = await mount("pix", { live: true });
    const snapshot = await backend.snapshot();
    await backend.updateSettings({ ...snapshot.settings, defaultPermission: "ask" });
    const create = vi.spyOn(backend, "createThread");
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Permissão" }).textContent).toBe("Pergunta antes de editar"));
    choose(screen.getByRole("combobox", { name: "Permissão" }), "Edita sem perguntar");
    type("uma tarefa");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0]).toMatchObject({ permission: "auto_edit" });
  });

  it("asks for trust at the first message when the project was left untrusted", async () => {
    Object.assign(globalThis, { isTauri: true });
    pickDirectory.mockResolvedValue("/home/dev/solto");
    const { backend } = await mount("pix", { live: true });
    const create = vi.spyOn(backend, "createThread");
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    choose(screen.getByRole("combobox", { name: "Projeto" }), /Adicionar projeto/);
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancelar" }));
    type("quero isso");
    fireEvent.keyDown(box(), { key: "Enter" });
    const dialog = await screen.findByRole("dialog", { name: /Confiar em solto/ });
    expect(create).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Confiar e abrir" }));
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
  });

  it("keeps the message and says what to do when the project only allows accounts that are gone", async () => {
    const { backend } = await mount("pix", { live: true });
    const create = vi.spyOn(backend, "createThread");
    // The list names an account that was disconnected: it must not turn into "every account".
    await act(async () => backend.setAllowedAccounts("loja-web", ["conta-que-saiu"]));
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    expect(screen.getByText(/só permite contas que não estão mais conectadas/)).toBeTruthy();
    type("não pode sumir");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(screen.getAllByText(/só permite contas que não estão mais conectadas/)).toHaveLength(2)); // the notice and the toast
    expect(create).not.toHaveBeenCalled();
    await waitFor(() => expect((box() as HTMLTextAreaElement).value).toBe("não pode sumir"));
    fireEvent.click(screen.getByRole("button", { name: "Abrir as configurações do projeto" }));
    expect(nav.get()).toMatchObject({ screen: "settings", settingsTab: "stages" });
  });

  it("keeps the message and says what to do when the accounts have no models yet", async () => {
    const demo = createDemoBackend({ now: 1_700_000_000_000 });
    const fake = await mount("pix", {
      snapshot: async () => {
        const snap = await demo.snapshot();
        return { ...snap, accounts: snap.accounts.map((a) => ({ ...a, models: [] })) };
      },
    });
    const create = vi.spyOn(fake.backend, "createThread");
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    expect(screen.getByText(/ainda não têm modelos/)).toBeTruthy();
    type("espera um pouco");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(screen.getAllByText(/ainda não têm modelos/)).toHaveLength(2));
    expect(create).not.toHaveBeenCalled();
    await waitFor(() => expect((box() as HTMLTextAreaElement).value).toBe("espera um pouco"));
  });

  it("shows a project without threads so it can be used", async () => {
    const { backend } = await mount("pix", { live: true });
    await act(async () => void (await backend.addProject("/home/dev/vazio")));
    fireEvent.click(within(screen.getByRole("complementary")).getAllByRole("button", { name: "Nova thread" }).at(-1) as HTMLElement);
    expect(screen.getByRole("combobox", { name: "Projeto" }).textContent).toBe("vazio");
  });
});

describe("right panel", () => {
  it("loads only the visible tab and moves between tabs with the arrow keys", async () => {
    const { backend } = await mount("pix");
    const git = vi.spyOn(backend, "gitStatus");
    const pr = vi.spyOn(backend, "prRefresh");
    const dir = vi.spyOn(backend, "listDir");
    expect(screen.getByRole("tab", { name: "Git" }).getAttribute("aria-selected")).toBe("true");
    await screen.findByText("apex/checkout-pix");
    expect(pr).not.toHaveBeenCalled();
    expect(dir).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("tablist"), { key: "ArrowRight" });
    expect(screen.getByRole("tab", { name: "PR" }).getAttribute("aria-selected")).toBe("true");
    await waitFor(() => expect(pr).toHaveBeenCalledWith("pix"));
    expect(dir).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("tablist"), { key: "ArrowLeft" });
    fireEvent.keyDown(screen.getByRole("tablist"), { key: "ArrowLeft" });
    await waitFor(() => expect(dir).toHaveBeenCalledWith("pix", ""));
    expect(git.mock.calls.length).toBeGreaterThanOrEqual(1);
  });

  it("commits and clears the message", async () => {
    const { backend } = await mount("pix");
    const commit = vi.spyOn(backend, "commit");
    const input = await screen.findByRole("textbox", { name: "Mensagem do commit" });
    fireEvent.change(input, { target: { value: "Adiciona Pix" } });
    fireEvent.click(screen.getByRole("button", { name: "Fazer commit" }));
    await waitFor(() => expect(commit).toHaveBeenCalledWith("pix", "Adiciona Pix"));
    await waitFor(() => expect(screen.getByText("Tudo em commit. O agente continua trabalhando na mesma branch.")).toBeTruthy());
  });

  it("tells the engine which thread is open", async () => {
    const { backend } = await mount("pix");
    const open = vi.spyOn(backend, "openThread");
    fireEvent.click(within(screen.getByRole("complementary")).getByRole("button", { name: /Filtro de preço/ }));
    await waitFor(() => expect(open).toHaveBeenCalledWith("filtro"));
  });

  it("shows the PR of a task and sends 'Revisar mudanças' to the board", async () => {
    nav.openThreads();
    await mount("login");
    fireEvent.click(screen.getByRole("tab", { name: "PR" }));
    expect(await screen.findByText("Carrega a lista de países só quando precisa")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Revisar mudanças" }));
    expect(nav.get()).toMatchObject({ screen: "board", taskId: "login" });
  });
});

describe("side columns", () => {
  it("hides and brings back the sidebar from its button, from the header and with Ctrl+B, and remembers it", async () => {
    await mount("pix");
    const side = () => document.querySelector<HTMLElement>("[data-column='threads.sidebar']") as HTMLElement;
    expect(screen.queryByRole("button", { name: /Mostrar barra lateral/ })).toBeNull();
    fireEvent.click(within(side()).getByRole("button", { name: /Ocultar barra lateral/ }));
    expect(side().hidden).toBe(true);
    expect(JSON.parse(localStorage.getItem("apex.column.threads.sidebar") ?? "null")).toMatchObject({ collapsed: true });
    const show = screen.getByRole("button", { name: /Mostrar barra lateral/ });
    expect(within(screen.getByRole("banner")).getByRole("button", { name: /Mostrar barra lateral/ })).toBe(show); // in the content header
    fireEvent.click(show);
    expect(side().hidden).toBe(false);
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(side().hidden).toBe(true);
    cleanup();
    await mount("pix"); // a new session
    expect(side().hidden).toBe(true);
  });

  it("the right panel has one way to close, and its restore button is in the header", async () => {
    await mount("pix");
    const panel = () => document.querySelector<HTMLElement>("[data-column='threads.panel']") as HTMLElement;
    expect(screen.getAllByRole("button", { name: "Ocultar painel lateral" })).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Ocultar painel lateral" }));
    expect(panel().hidden).toBe(true);
    fireEvent.click(within(screen.getByRole("banner")).getByRole("button", { name: "Mostrar painel lateral" }));
    expect(panel().hidden).toBe(false);
    expect(within(panel()).getByRole("separator", { name: "Redimensionar painel lateral" }).getAttribute("aria-valuenow")).toBe("368");
  });

  it("the sidebar is resized with the keyboard", async () => {
    await mount("pix");
    const handle = screen.getByRole("separator", { name: "Redimensionar barra lateral" });
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(handle.getAttribute("aria-valuenow")).toBe("304");
    expect((handle.parentElement as HTMLElement).style.getPropertyValue("--column-w")).toBe("304px");
  });
});
