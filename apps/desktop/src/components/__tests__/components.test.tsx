import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Message, type Thread } from "../../lib/protocol";
import { FileTree } from "../right-panel/FileTree";
import { ChatPanel, WorkspaceChip } from "../threads/ChatPanel";
import { TitleBar } from "../common/TitleBar";
import { resetModelCache } from "../../lib/agentCaps";
import { AgentsStatus, dur, pace, tokens } from "../sidebar/AgentsStatus";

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

/** O modo de operação fica no rodapé do seletor de modelo. */
async function pickMode(value: string) {
  await userEvent.click(screen.getByLabelText("Modelo"));
  await pick("Modo de operação", value);
  await userEvent.keyboard("{Escape}");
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
    await pickMode("plan");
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
    expect(screen.queryByRole("radiogroup", { name: "Esforço" })).toBeNull();
    await userEvent.click(screen.getByLabelText("Modo de operação"));
    expect(screen.queryByRole("menuitemradio", { name: "Aprovar por mim" })).toBeNull();
    await userEvent.keyboard("{Escape}{Escape}");
    await pickMode("plan");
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
  it("lista só agentes instalados e com login", async () => {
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
    expect(screen.queryByText("gemini")).toBeNull();
    expect(screen.queryByText("codex")).toBeNull();
    expect(screen.queryByText(/não instalado|sem login/)).toBeNull();
  });

  it("avisa quando não há assinatura ativa", async () => {
    const zero = { input_tokens: 0, output_tokens: 0, cost_usd: 0, turns: 0 };
    const { api } = mockApi({
      [M.AGENT_STATUS]: () => [{ agent: "gemini", installed: false, binary_path: null, version: null, logged_in: null, usage: zero }],
    });
    render(<ApiProvider api={api}><AgentsStatus /></ApiProvider>);
    expect(await screen.findByText("Nenhuma assinatura ativa")).toBeInTheDocument();
  });
});

describe("WorkspaceChip", () => {
  const base = { id: "t", project_id: "p", agent: "claude" as const, title: "x", agent_session_id: null, state: "idle" as const, created_at: 0 };
  const wts = [
    { path: "/repo", branch: "main", head: "abc1234def", is_main: true, locked: false },
    { path: "/repo-wt/feat", branch: "feat/limites", head: "def5678", is_main: false, locked: false },
  ];
  it("mostra só a branch na worktree principal", async () => {
    const { api } = mockApi({ [M.WORKTREE_LIST]: () => wts });
    render(<ApiProvider api={api}><WorkspaceChip thread={{ ...base, worktree_path: "/repo" }} /></ApiProvider>);
    expect(await screen.findByText("main")).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Worktree/)).toBeNull();
  });
  it("marca worktree secundária com a branch", async () => {
    const { api } = mockApi({ [M.WORKTREE_LIST]: () => wts });
    render(<ApiProvider api={api}><WorkspaceChip thread={{ ...base, worktree_path: "/repo-wt/feat/" }} /></ApiProvider>);
    expect(await screen.findByText("feat/limites")).toBeInTheDocument();
    expect(screen.getByText("feat")).toBeInTheDocument();
    expect(screen.getByLabelText("Worktree feat: /repo-wt/feat/")).toHaveAttribute("data-tip", "/repo-wt/feat/");
    expect(screen.getByLabelText("Branch feat/limites")).toBeInTheDocument();
  });
});

describe("limites das assinaturas", () => {
  const usage = { input_tokens: 0, output_tokens: 0, cost_usd: 0, turns: 0 };
  it("mostra 5h e semanal e abre o popover com ritmo e histórico", async () => {
    const now = Date.now() / 1000;
    const { api, calls } = mockApi({
      [M.AGENT_STATUS]: () => [{ agent: "claude", installed: true, binary_path: "/b", version: "1", logged_in: true, usage }],
      [M.AGENT_LIMITS]: () => [{
        agent: "claude", plan: "pro", updated_at: now, error: null,
        five_hour: { used_percent: 57, window_minutes: 300, resets_at: now + 3 * 3600 + 41 * 60 },
        weekly: { used_percent: 43, window_minutes: 10080, resets_at: now + 4 * 86400 + 3 * 3600 },
      }],
      [M.AGENT_USAGE_HISTORY]: () => ({ agent: "claude", error: null, periods: [
        { label: "24h", hours: 24, tokens: 26_000_000, sessions: 12 },
        { label: "30d", hours: 720, tokens: 3_100_000_000, sessions: 1 },
      ] }),
    });
    render(<ApiProvider api={api}><AgentsStatus /></ApiProvider>);
    await userEvent.click(await screen.findByRole("button", { name: "Limites de Claude" }));
    const pop = screen.getByRole("dialog", { name: "Limites de Claude" });
    expect(pop).toHaveTextContent("43% livre");
    expect(pop).toHaveTextContent("Reinicia em 3h 41m");
    expect(pop).toHaveTextContent("57% livre");
    expect(pop).toHaveTextContent("Reinicia em 4d 3h");
    expect(screen.getByRole("meter", { name: "5h: 43% livre" })).toHaveAttribute("aria-valuenow", "43");
    await userEvent.click(screen.getByRole("button", { name: "Detalhes" }));
    await waitFor(() => expect(pop).toHaveTextContent("26 mi tokens"));
    expect(pop).toHaveTextContent("12 sessões recentes");
    expect(pop).toHaveTextContent("3,1 bi tokens");
    expect(pop).toHaveTextContent("1 sessão recente");
    expect(calls.some((c) => c.method === M.AGENT_USAGE_HISTORY)).toBe(true);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("mantém os últimos limites quando a consulta falha", async () => {
    const now = Date.now() / 1000;
    const { api } = mockApi({
      [M.AGENT_STATUS]: () => [{ agent: "claude", installed: true, binary_path: "/b", version: "1", logged_in: true, usage }],
      [M.AGENT_LIMITS]: () => [{
        agent: "claude", plan: "pro", updated_at: now - 20 * 60, error: "token expirado — use o Claude Code para renová-lo",
        five_hour: { used_percent: 30, window_minutes: 300, resets_at: now + 3600 }, weekly: null,
      }],
    });
    render(<ApiProvider api={api}><AgentsStatus /></ApiProvider>);
    const btn = await screen.findByRole("button", { name: "Limites de Claude" });
    expect(btn).toHaveTextContent("desatualizado");
    await userEvent.click(btn);
    expect(screen.getByRole("status")).toHaveTextContent("Última leitura há 20m · token expirado");
  });

  it("calcula ritmo, déficit e esgotamento", () => {
    // 5h, metade do tempo passado, 75% usado → 25% acima do ritmo, esgota em 50min
    const p = pace({ used_percent: 75, window_minutes: 300, resets_at: 1000 + 150 * 60 }, 1000)!;
    expect(p.elapsed).toBeCloseTo(0.5);
    expect(p.deficit).toBeCloseTo(0.25);
    expect(p.runsOut).toBeCloseTo(50 * 60);
    // ritmo baixo: dura até reiniciar
    expect(pace({ used_percent: 10, window_minutes: 300, resets_at: 1000 + 150 * 60 }, 1000)!.runsOut).toBeNull();
    expect(pace({ used_percent: 0, window_minutes: 300, resets_at: null }, 1000)).toBeNull();
    expect(dur(3 * 86400 + 19 * 3600)).toBe("3d 19h");
    expect(tokens(248_000_000)).toBe("248 mi");
  });
});

describe("TitleBar", () => {
  it("alterna as barras laterais e esconde os botões da janela fora do Tauri", async () => {
    const onLeft = vi.fn(), onRight = vi.fn();
    render(<TitleBar left right={false} onToggleLeft={onLeft} onToggleRight={onRight} />);
    await userEvent.click(screen.getByRole("button", { name: "Recolher barra lateral esquerda" }));
    await userEvent.click(screen.getByRole("button", { name: "Mostrar barra lateral direita" }));
    expect(onLeft).toHaveBeenCalledOnce();
    expect(onRight).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: "Fechar" })).toBeNull();
  });

  it("desabilita o alternar do painel esquerdo quando indisponível (view Tasks)", async () => {
    const onLeft = vi.fn();
    render(<TitleBar left={false} right onToggleLeft={onLeft} onToggleRight={() => {}} leftDisabled />);
    const btn = screen.getByRole("button", { name: "Expandir barra lateral esquerda" });
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute("title", "Painel de projetos disponível no Início");
    await userEvent.click(btn);
    expect(onLeft).not.toHaveBeenCalled();
  });

  it("desabilita o alternar do painel direito quando indisponível (view Tasks)", async () => {
    const onRight = vi.fn();
    render(<TitleBar left right={false} onToggleLeft={() => {}} onToggleRight={onRight} rightDisabled />);
    const btn = screen.getByRole("button", { name: "Mostrar barra lateral direita" });
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute("title", "Painel lateral disponível no Início");
    expect(btn).toHaveAttribute("data-tip", "Painel lateral disponível no Início");
    await userEvent.click(btn);
    expect(onRight).not.toHaveBeenCalled();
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
