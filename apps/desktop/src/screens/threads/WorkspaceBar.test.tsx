import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../../api";
import { createDemoBackend } from "../../api/demo";
import { Toaster } from "../../components/Toast";
import { nav } from "../../nav";
import { initStore } from "../../store";
import { choose } from "../../test/dropdown";
import { fakeBackend } from "../../test/fakeBackend";
import type { Branches } from "../../types";
import { ThreadsScreen } from "./ThreadsScreen";

/** The demo backend itself, so settings and projects reach the store as they do in the app. */
async function mountNew(projectId = "loja-web", over?: Partial<Branches>) {
  const backend = createDemoBackend({ now: 1_700_000_000_000, actionDelayMs: 0 });
  if (over) {
    const real = backend.listBranches.bind(backend);
    vi.spyOn(backend, "listBranches").mockImplementation(async (id) => ({ ...(await real(id)), ...over }));
  }
  setBackend(backend);
  await initStore(backend).start();
  nav.openThread("pix");
  render(<><ThreadsScreen /><Toaster /></>);
  await screen.findByRole("heading", { level: 1 });
  fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
  if (projectId !== "loja-web") choose(screen.getByRole("combobox", { name: "Projeto" }), projectId);
  return backend;
}
const box = () => screen.getByRole("textbox", { name: "Mensagem" }) as HTMLTextAreaElement;
const type = (text: string) => fireEvent.change(box(), { target: { value: text } });
const send = () => fireEvent.keyDown(box(), { key: "Enter" });
const bar = () => screen.getByRole("region", { name: "Onde esta conversa trabalha" });
const mode = () => within(bar()).getByRole("combobox", { name: "Onde trabalha" });
const right = (name: string) => within(bar()).findByRole("combobox", { name });

beforeEach(() => {
  localStorage.clear();
  nav.openThreads();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("the workspace bar of a new thread", () => {
  it("starts in the current folder, on the branch that is checked out, and sends no branch for it", async () => {
    const backend = await mountNew();
    const create = vi.spyOn(backend, "createThread");
    expect(mode().textContent).toBe("Pasta atual");
    expect((await right("Branch")).textContent).toBe("feature/checkout-pix");
    type("só olhar");
    send();
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0].workspace).toEqual({ type: "current", branch: null });
  });

  it("switches the branch for this thread: in-use branches are disabled and remote-only ones are offered", async () => {
    const backend = await mountNew();
    const create = vi.spyOn(backend, "createThread");
    const branch = await right("Branch");
    fireEvent.click(branch);
    const list = screen.getByRole("listbox");
    expect(within(list).getByRole("option", { name: /apex\/filtro-categoria/ }).getAttribute("aria-disabled")).toBe("true");
    expect(within(list).getByRole("option", { name: /develop/ }).textContent).toContain("Só no origin");
    fireEvent.click(within(list).getByRole("option", { name: /fix\/cupom-duplicado/ }));
    type("trocar");
    send();
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0].workspace).toEqual({ type: "current", branch: "fix/cupom-duplicado" });
  });

  it("a worktree offers the bases, with the default first, and sends no base until the user picks one", async () => {
    const backend = await mountNew();
    const create = vi.spyOn(backend, "createThread");
    choose(mode(), /^Nova worktree/);
    const base = await right("De onde a worktree parte");
    expect(base.textContent).toBe("a partir de origin/main (padrão)");
    type("em outra cópia");
    send();
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0].workspace).toEqual({ type: "worktree", base: null });
  });

  it("sends the base the user picked, and only for this thread", async () => {
    const backend = await mountNew();
    const create = vi.spyOn(backend, "createThread");
    choose(mode(), /^Nova worktree/);
    choose(await right("De onde a worktree parte"), "a partir de origin/develop");
    type("partir do develop");
    send();
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    expect(create.mock.calls[0]?.[0].workspace).toEqual({ type: "worktree", base: { type: "remote", name: "develop" } });
    // The next new thread starts from the settings again.
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    expect(mode().textContent).toBe("Pasta atual");
  });

  it("starts in a worktree from the local branch when the settings say so", async () => {
    const backend = await mountNew();
    const snap = await backend.snapshot();
    await backend.updateSettings({ ...snap.settings, newThreadWorkspace: "worktree", worktreeBase: "local_default" });
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    await waitFor(() => expect(mode().textContent).toBe("Nova worktree"));
    expect((await right("De onde a worktree parte")).textContent).toBe("a partir de main (padrão)");
  });

  it("says the default is the local branch when the project has no remote", async () => {
    await mountNew("api-pagamentos");
    choose(mode(), /^Nova worktree/);
    expect((await right("De onde a worktree parte")).textContent).toBe("a partir de main (padrão)");
  });

  it("offers only the current folder when the project is not a repository or has no commits", async () => {
    for (const [over, note] of [
      [{ isRepo: false, hasCommits: false, current: null, default: null, local: [], remote: [] }, /Não é um repositório Git/],
      [{ hasCommits: false, current: null, default: null, local: [], remote: [] }, /Ainda sem commits/],
    ] as [Partial<Branches>, RegExp][]) {
      await mountNew("loja-web", over);
      await within(bar()).findByText(note);
      fireEvent.click(mode());
      expect(within(screen.getByRole("listbox")).getByRole("option", { name: /^Nova worktree/ }).getAttribute("aria-disabled")).toBe("true");
      cleanup();
    }
  });

  it("keeps the text and does not send twice while the worktree is prepared; the error brings the text back", async () => {
    const backend = await mountNew();
    let fail: (e: Error) => void = () => {};
    const create = vi.spyOn(backend, "createThread").mockImplementation(() => new Promise((_, reject) => (fail = reject)));
    choose(mode(), /^Nova worktree/);
    type("uma vez só");
    send();
    send();
    fireEvent.click(screen.getByRole("button", { name: "Enviar" }));
    await screen.findByText("Preparando a worktree…");
    expect(create).toHaveBeenCalledTimes(1);
    await act(async () => fail(new Error("não deu para atualizar origin/main")));
    await waitFor(() => expect(screen.queryByText("Preparando a worktree…")).toBeNull());
    expect(box().value).toBe("uma vez só");
    expect(await screen.findAllByText(/não deu para atualizar origin\/main/)).not.toHaveLength(0);
    // Sending again is possible after the error.
    create.mockImplementation(() => new Promise(() => {}));
    send();
    await waitFor(() => expect(create).toHaveBeenCalledTimes(2));
  });

  it("reads the branches of the project that is chosen and drops an answer for the one that was left", async () => {
    const backend = await mountNew();
    const real = backend.listBranches.bind(backend);
    const late: Record<string, (b: Branches) => void> = {};
    vi.spyOn(backend, "listBranches").mockImplementation((id) =>
      id === "api-pagamentos" ? real(id) : new Promise((resolve) => (late[id] = resolve)),
    );
    fireEvent.click(screen.getByRole("button", { name: "Nova thread" }));
    choose(screen.getByRole("combobox", { name: "Projeto" }), "api-pagamentos");
    expect((await right("Branch")).textContent).toBe("main");
    await act(async () => late["loja-web"]?.(await real("loja-web")));
    expect((await right("Branch")).textContent).toBe("main");
  });

  it("reads the branches again when the window gets focus back", async () => {
    const backend = await mountNew();
    const read = vi.spyOn(backend, "listBranches");
    await right("Branch");
    const before = read.mock.calls.length;
    await act(async () => void window.dispatchEvent(new Event("focus")));
    expect(read.mock.calls.length).toBe(before + 1);
  });
});

describe("the workspace of a thread that exists", () => {
  async function open(threadId: string) {
    const fake = fakeBackend();
    setBackend(fake.backend);
    await initStore(fake.backend).start();
    nav.openThread(threadId);
    render(<ThreadsScreen />);
    await screen.findByRole("heading", { level: 1 });
  }

  it("says that a worktree thread works in a worktree and where it started, without a way to change it", async () => {
    await open("filtro");
    const info = screen.getByRole("region", { name: "Onde esta conversa trabalha" });
    expect(info.textContent).toContain("Worktree");
    expect(info.textContent).toContain("a partir de origin/main");
    expect(within(info).queryByRole("combobox")).toBeNull();
  });

  it("says that a loose thread without a worktree works in the project folder", async () => {
    const backend = createDemoBackend({ now: 1_700_000_000_000, actionDelayMs: 0 });
    setBackend(backend);
    await initStore(backend).start();
    const created = await backend.createThread({
      projectId: "loja-web", text: "olhar", selection: { accountId: "cp", model: "opus", effort: "high" }, permission: "full", workspace: { type: "current", branch: null },
    } as Parameters<typeof backend.createThread>[0]);
    nav.openThread(created.id);
    render(<ThreadsScreen />);
    await screen.findByRole("heading", { level: 1 });
    await waitFor(() => expect(screen.getByRole("region", { name: "Onde esta conversa trabalha" })).toBeTruthy());
    const info = screen.getByRole("region", { name: "Onde esta conversa trabalha" });
    expect(info.textContent).toContain("Pasta atual");
    expect(info.textContent).not.toContain("Worktree");
  });
});
