import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../../App";
import { ApiProvider } from "../../lib/api";
import { M, type Thread } from "../../lib/protocol";
import { saveTasks, loadTasks, type Task } from "../../lib/tasks";
import { mockApi } from "../../test/mockApi";
import { Footer } from "../footer/Footer";
import { TasksPage } from "../tasks/TasksPage";
import { ChatPanel } from "../threads/ChatPanel";
import { Markdown } from "../threads/Markdown";

const task = (id: string, lane: Task["lane"] = "backlog"): Task => ({ id, title: id, lane, createdAt: 1 });

beforeEach(() => { localStorage.clear(); delete document.documentElement.dataset.theme; });

it("aplica ao iniciar o tema salvo no daemon", async () => {
  const { api } = mockApi({ [M.SETTINGS_GET]: () => ({ default_agent: "claude", theme: "light", worktree_root: "/w" }) });
  render(<ApiProvider api={api}><App /></ApiProvider>);
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe("light"));
  expect(localStorage.getItem("apex.theme")).toBe("light");
});

it("só links da web são clicáveis nas respostas", () => {
  render(<Markdown>{"[site](https://a.dev) [arquivo](src/main.rs)"}</Markdown>);
  expect(screen.getByRole("link")).toHaveAttribute("href", "https://a.dev");
  expect(screen.getByText("arquivo").closest("a")).toBeNull();
});

describe("Tarefas pelo teclado", () => {
  it("renomeia, descreve e move sem arrastar; o foco volta ao botão", async () => {
    saveTasks([task("um"), task("dois", "todo")]);
    render(<TasksPage />);
    screen.getByRole("button", { name: "Editar ou mover um" }).focus();
    await userEvent.keyboard("{Enter}");
    await userEvent.clear(screen.getByLabelText("Título da tarefa"));
    await userEvent.type(screen.getByLabelText("Título da tarefa"), "novo");
    await userEvent.type(screen.getByLabelText("Descrição da tarefa"), "detalhe");
    await userEvent.selectOptions(screen.getByLabelText("Raia"), "done");
    await userEvent.click(screen.getByRole("button", { name: "Salvar" }));
    expect(loadTasks().find((t) => t.id === "um")).toMatchObject({ title: "novo", description: "detalhe", lane: "done" });
    expect(screen.getByRole("button", { name: "Editar ou mover novo" })).toHaveFocus();
  });

  it("desfaz a exclusão na mesma posição", async () => {
    saveTasks([task("a"), task("b"), task("c")]);
    render(<TasksPage />);
    await userEvent.click(screen.getByRole("button", { name: "Excluir b" }));
    expect(loadTasks().map((t) => t.id)).toEqual(["a", "c"]);
    expect(screen.getByRole("button", { name: "Desfazer" })).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(loadTasks().map((t) => t.id)).toEqual(["a", "b", "c"]);
  });
});

it("não puxa a conversa para o fim enquanto o usuário lê o histórico", async () => {
  const thread: Thread = { id: "t1", project_id: "p", worktree_path: "/r", agent: "claude", title: "x", agent_session_id: null, state: "running", created_at: 0 };
  const { api, emit } = mockApi({ [M.THREAD_MESSAGES]: () => [{ id: "m", thread_id: "t1", role: "user", content: "oi", created_at: 1 }] });
  const { container } = render(<ApiProvider api={api}><ChatPanel thread={thread} /></ApiProvider>);
  await screen.findByText("oi");
  const scroll = vi.fn();
  Element.prototype.scrollIntoView = scroll;
  const box = container.querySelector(".messages")!;
  Object.defineProperties(box, { scrollHeight: { value: 2000 }, clientHeight: { value: 500 } });
  fireEvent.scroll(box, { target: { scrollTop: 0 } });
  act(() => emit({ method: M.EV_THREAD_EVENT, params: { thread_id: "t1", event: { type: "text", text: "novo" } } }));
  expect(scroll).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: /Novas mensagens/ }));
  expect(scroll).toHaveBeenCalledOnce();
  expect(screen.queryByRole("button", { name: /Novas mensagens/ })).toBeNull();
});

it("Esc fecha o painel de atualizações e devolve o foco", async () => {
  const { api } = mockApi({ [M.AGENT_UPDATES]: () => [] });
  render(<ApiProvider api={api}><Footer readMemory={async () => null} /></ApiProvider>);
  const btn = screen.getByRole("button", { name: /Atualizações das CLIs/ });
  await userEvent.click(btn);
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(btn).toHaveFocus();
});
