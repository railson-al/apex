import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Message, type Thread } from "../../lib/protocol";
import { FileTree } from "../right-panel/FileTree";
import { ChatPanel } from "../threads/ChatPanel";
import { resetModelCache } from "../threads/RunOptionsBar";
import { AgentsStatus } from "../sidebar/AgentsStatus";

const thread: Thread = {
  id: "t1", project_id: "p", worktree_path: "/r", agent: "claude", title: "x",
  agent_session_id: null, state: "idle", created_at: 0,
};

describe("FileTree", () => {
  it("expande diretórios e abre arquivos", async () => {
    const onOpen = vi.fn();
    render(<FileTree onOpen={onOpen} nodes={[
      { name: "src", path: "src", is_dir: true, children: [{ name: "main.rs", path: "src/main.rs", is_dir: false }] },
      { name: "a.txt", path: "a.txt", is_dir: false },
    ]} />);
    expect(screen.queryByText("main.rs")).toBeNull();
    await userEvent.click(screen.getByText(/src/));
    await userEvent.click(screen.getByText("main.rs"));
    expect(onOpen).toHaveBeenCalledWith("src/main.rs");
  });
});

/** Abre o dropdown `label` e escolhe a opção cujo valor é `value`. */
async function pick(label: string, value: string) {
  await userEvent.click(screen.getByLabelText(label));
  const items = screen.getAllByRole("menuitemradio");
  const menu = screen.getByRole("menu", { name: label });
  const opt = items.find((i) => menu.contains(i) && i.getAttribute("data-v") === value);
  if (!opt) throw new Error(`opção ${value} não encontrada em ${label}`);
  await userEvent.click(opt);
}

/** Abre o seletor de modelo e escolhe o esforço. */
async function pickEffort(label: string) {
  await userEvent.click(screen.getByLabelText("Modelo"));
  await userEvent.click(screen.getByRole("radio", { name: label }));
  await userEvent.keyboard("{Escape}");
}

describe("ChatPanel", () => {
  it("Claude: envia modo, modelo e effort escolhidos", async () => {
    localStorage.clear();
    const { api, calls } = mockApi({
      [M.THREAD_MESSAGES]: () => [],
      [M.THREAD_SEND]: (p) => ({ id: "m1", thread_id: "t1", role: "user", content: p.text, created_at: 1 }),
    });
    render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, agent: "claude" }} /></ApiProvider>);
    await pick("Modo de operação", "plan");
    await pick("Modelo", "claude-opus-5-5");
    await pickEffort("Máximo");
    await userEvent.type(screen.getByLabelText("Mensagem"), "oi");
    await userEvent.click(screen.getByText("Enviar"));
    await screen.findByText("oi");
    expect(calls.find((c) => c.method === M.THREAD_SEND)?.params).toEqual({
      id: "t1", text: "oi", options: { permission_mode: "plan", model: "claude-opus-5-5", effort: "max" },
    });
  });

  it("Codex: modelo e effort próprios; OpenCode: sem effort e modelo livre", async () => {
    localStorage.clear();
    resetModelCache();
    const { api, calls } = mockApi({
      [M.THREAD_MESSAGES]: () => [],
      [M.THREAD_SEND]: (p) => ({ id: "m1", thread_id: p.id, role: "user", content: p.text, created_at: 1 }),
    });
    const { unmount } = render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, agent: "codex" }} /></ApiProvider>);
    await pick("Modelo", "gpt-6.2-sol");
    await pickEffort("Extra alto");
    await userEvent.type(screen.getByLabelText("Mensagem"), "a");
    await userEvent.click(screen.getByText("Enviar"));
    await screen.findByText("a");
    expect((calls.find((c) => c.method === M.THREAD_SEND)?.params as { options: unknown } | undefined)?.options).toEqual({
      permission_mode: "auto", effort: "xhigh", model: "gpt-6.2-sol",
    });
    unmount();

    render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, id: "t2", agent: "opencode" }} /></ApiProvider>);
    await userEvent.click(screen.getByLabelText("Modelo"));
    expect(screen.queryByRole("radiogroup", { name: "Effort" })).toBeNull();
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByLabelText("Modo de operação"));
    expect(screen.queryByRole("menuitemradio", { name: "Aprovar por mim" })).toBeNull();
    await userEvent.keyboard("{Escape}");
    await pick("Modo de operação", "plan");
    await userEvent.click(screen.getByLabelText("Modelo"));
    await userEvent.type(screen.getByLabelText("Buscar modelos…"), "opencode/big-pickle{Enter}");
    await userEvent.type(screen.getByLabelText("Mensagem"), "b");
    await userEvent.click(screen.getByText("Enviar"));
    await screen.findByText("b");
    expect((calls.filter((c) => c.method === M.THREAD_SEND)[1]?.params as { options: unknown } | undefined)?.options).toEqual({
      permission_mode: "plan", model: "opencode/big-pickle",
    });
  });

  it("Codex: usa a lista de modelos da CLI e limita o effort ao modelo", async () => {
    localStorage.clear();
    resetModelCache();
    const { api, calls } = mockApi({
      [M.THREAD_MESSAGES]: () => [],
      [M.AGENT_MODELS]: () => ({
        agent: "codex",
        models: [
          { id: "gpt-novo", label: "GPT Novo", efforts: ["low", "medium", "high", "xhigh", "max"] },
          { id: "gpt-leve", label: "GPT Leve", efforts: ["low", "medium"] },
        ],
      }),
      [M.THREAD_SEND]: (p) => ({ id: "m1", thread_id: p.id, role: "user", content: p.text, created_at: 1 }),
    });
    render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, agent: "codex" }} /></ApiProvider>);
    await waitFor(() => expect(calls.some((c) => c.method === M.AGENT_MODELS)).toBe(true));
    await userEvent.click(screen.getByLabelText("Modelo"));
    expect(await screen.findByRole("menuitemradio", { name: "GPT Novo" })).toBeInTheDocument();
    expect(screen.queryByRole("menuitemradio", { name: "GPT-6.2-Sol" })).toBeNull(); // fallback substituído
    await userEvent.keyboard("{Escape}");
    await pickEffort("Máximo");
    await pick("Modelo", "gpt-leve");
    // max não existe no gpt-leve: volta para medium e some da lista
    await userEvent.click(screen.getByLabelText("Modelo"));
    expect(screen.getByRole("radio", { name: "Médio" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("radio", { name: "Máximo" })).toBeNull();
    await userEvent.keyboard("{Escape}");
    await userEvent.type(screen.getByLabelText("Mensagem"), "c");
    await userEvent.click(screen.getByText("Enviar"));
    await screen.findByText("c");
    expect((calls.find((c) => c.method === M.THREAD_SEND)?.params as { options: unknown } | undefined)?.options).toEqual({
      permission_mode: "auto", effort: "medium", model: "gpt-leve",
    });
    expect(calls.filter((c) => c.method === M.AGENT_MODELS)).toHaveLength(1);
  });

  it("Codex: CLI sem lista de modelos cai na lista fixa", async () => {
    localStorage.clear();
    resetModelCache();
    const { api } = mockApi({
      [M.THREAD_MESSAGES]: () => [],
      [M.AGENT_MODELS]: () => ({ agent: "codex", models: [], error: "codex ausente" }),
    });
    render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, agent: "codex" }} /></ApiProvider>);
    await userEvent.click(screen.getByLabelText("Modelo"));
    expect(await screen.findByRole("menuitemradio", { name: "GPT-6.2-Sol" })).toBeInTheDocument();
  });

  it("envia mensagem e mostra eventos ao vivo", async () => {
    localStorage.clear();
    const history: Message[] = [];
    const { api, calls, emit } = mockApi({
      [M.THREAD_MESSAGES]: () => history,
      [M.THREAD_SEND]: (p) => ({ id: "m1", thread_id: "t1", role: "user", content: p.text, created_at: 1 }),
    });
    render(<ApiProvider api={api}><ChatPanel thread={thread} /></ApiProvider>);
    await userEvent.type(screen.getByLabelText("Mensagem"), "olá");
    await userEvent.click(screen.getByText("Enviar"));
    expect(await screen.findByText("olá")).toBeInTheDocument();
    expect(calls.find((c) => c.method === M.THREAD_SEND)?.params).toEqual({ id: "t1", text: "olá", options: { permission_mode: "auto", effort: "medium" } });

    act(() => emit({ method: M.EV_THREAD_EVENT, params: { thread_id: "t1", event: { type: "text", text: "resposta **ok**" } } }));
    expect(await screen.findByText("ok")).toBeInTheDocument();
    act(() => emit({ method: M.EV_THREAD_EVENT, params: { thread_id: "outra", event: { type: "text", text: "intruso" } } }));
    expect(screen.queryByText("intruso")).toBeNull();
  });

  it("mostra botão Parar quando a thread está rodando", async () => {
    const { api, calls } = mockApi({ [M.THREAD_MESSAGES]: () => [], [M.THREAD_CANCEL]: () => ({ cancelled: true }) });
    render(<ApiProvider api={api}><ChatPanel thread={{ ...thread, state: "running" }} /></ApiProvider>);
    await userEvent.click(screen.getByText("Parar"));
    expect(calls.some((c) => c.method === M.THREAD_CANCEL)).toBe(true);
  });
});

describe("AgentsStatus", () => {
  it("exibe estado de instalação, login e uso", async () => {
    const usage = { input_tokens: 1500, output_tokens: 500, cost_usd: 0.5, turns: 3 };
    const zero = { input_tokens: 0, output_tokens: 0, cost_usd: 0, turns: 0 };
    const { api } = mockApi({
      [M.AGENT_STATUS]: () => [
        { agent: "claude", installed: true, binary_path: "/b", version: "1", logged_in: true, usage },
        { agent: "gemini", installed: false, binary_path: null, version: null, logged_in: null, usage: zero },
        { agent: "codex", installed: true, binary_path: "/c", version: "1", logged_in: false, usage: zero },
      ],
    });
    render(<ApiProvider api={api}><AgentsStatus /></ApiProvider>);
    await waitFor(() => expect(screen.getByText(/2.0k tokens · 3 turnos · \$0.50/)).toBeInTheDocument());
    expect(screen.getByText("não instalado")).toBeInTheDocument();
    expect(screen.getByText("sem login")).toBeInTheDocument();
  });
});

describe("useAsync", () => {
  it("descarta respostas antigas fora de ordem", async () => {
    const { renderHook } = await import("@testing-library/react");
    const { useAsync } = await import("../../hooks/useAsync");
    const resolvers: Record<string, (v: string) => void> = {};
    const { result, rerender } = renderHook(({ k }) =>
      useAsync(() => new Promise<string>((r) => { resolvers[k] = r; }), [k]), { initialProps: { k: "a" } });
    rerender({ k: "b" });
    await act(async () => { resolvers.b("B"); });
    await act(async () => { resolvers.a("A"); });
    expect(result.current.data).toBe("B");
  });
});

describe("FileTree teclado", () => {
  it("abre arquivo com Enter", async () => {
    const onOpen = vi.fn();
    render(<FileTree onOpen={onOpen} nodes={[{ name: "a.txt", path: "a.txt", is_dir: false }]} />);
    (screen.getByText("a.txt").closest("[role=button]") as HTMLElement).focus();
    await userEvent.keyboard("{Enter}");
    expect(onOpen).toHaveBeenCalledWith("a.txt");
  });
});
