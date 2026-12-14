import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { M, type Project, type Thread } from "../../lib/protocol";
import { mockApi } from "../../test/mockApi";
import { ConfirmHost } from "../common/ConfirmHost";
import { ThreadsPanel } from "../threads/ThreadsPanel";

const project: Project = { id: "p", name: "P", path: "/r", created_at: 1, default_agent: "codex" };
const thread = (id: string, extra: Partial<Thread> = {}): Thread => ({
  id, project_id: "p", worktree_path: "/r", agent: "claude", title: id, agent_session_id: null, state: "idle", created_at: 1, ...extra,
});

function setup(list: Thread[]) {
  const m = mockApi({
    [M.THREAD_LIST]: () => [...list],
    [M.THREAD_CREATE]: ({ agent }) => { const t = thread("Nova", { agent: agent ?? "codex" }); list.unshift(t); return t; },
    [M.THREAD_DELETE]: ({ id }) => { list.splice(list.findIndex((t) => t.id === id), 1); return null; },
    [M.THREAD_MESSAGES]: () => [], [M.WORKTREE_LIST]: () => [], [M.AGENT_MODELS]: () => ({ models: [] }),
  });
  render(<ApiProvider api={m.api}><ConfirmHost /><ThreadsPanel selection={{ project, worktree: "/r" }} /></ApiProvider>);
  return (method: string = M.THREAD_CREATE) => m.calls.filter((c) => c.method === method).map((c) => c.params);
}

it("o + abre a escolha do agente, e escolher já cria e abre a thread", async () => {
  const created = setup([thread("Antiga")]);
  await screen.findByRole("button", { name: /Claude.*Antiga/ });
  await userEvent.click(screen.getByRole("button", { name: "Nova thread" }));
  expect(created()).toEqual([]);
  expect(screen.getByRole("menuitem", { name: "Padrão do projeto" })).toHaveTextContent("Codex");
  await userEvent.click(screen.getByRole("menuitem", { name: "Gemini" }));
  expect(created()).toEqual([{ project_id: "p", worktree_path: "/r", agent: "gemini" }]);
  expect(await screen.findByRole("button", { name: /Gemini.*Nova/ })).toHaveAttribute("aria-current", "true");
});

it("o padrão do projeto deixa a escolha com o daemon", async () => {
  const created = setup([]);
  await userEvent.click(screen.getByRole("button", { name: "Nova thread" }));
  await userEvent.click(screen.getByRole("menuitem", { name: "Padrão do projeto" }));
  expect(created()).toEqual([{ project_id: "p", worktree_path: "/r" }]);
});

it("a aba informa o estado da thread sem depender de cor", async () => {
  setup([thread("A", { state: "running" }), thread("B", { state: "error" })]);
  expect(await screen.findByRole("button", { name: /Claude, trabalhando.*A/ })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Claude, com erro.*B/ })).toBeInTheDocument();
});

it("o × só apaga a thread depois da confirmação", async () => {
  const calls = setup([thread("A")]);
  const close = await screen.findByRole("button", { name: "Apagar thread A" });
  await userEvent.click(close);
  await userEvent.click(await screen.findByRole("button", { name: "Cancelar" }));
  expect(calls(M.THREAD_DELETE)).toEqual([]);
  expect(close).toHaveFocus();
  await userEvent.click(close);
  expect(calls(M.THREAD_DELETE)).toEqual([]);
  await userEvent.click(await screen.findByRole("button", { name: "Apagar" }));
  expect(calls(M.THREAD_DELETE)).toEqual([{ id: "A" }]);
  expect(screen.queryByRole("button", { name: "Apagar thread A" })).toBeNull();
});
