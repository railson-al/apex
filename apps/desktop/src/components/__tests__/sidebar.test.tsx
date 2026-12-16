import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Project } from "../../lib/protocol";
import { endsWithQuestion, handleNotification, installActivity, isBackgroundTool, resetActivity, threadStatus } from "../../lib/activity";
import { Sidebar } from "../sidebar/Sidebar";
import { NewProjectDialog, folderName } from "../sidebar/NewProjectDialog";
import { NavRail } from "../sidebar/NavRail";

const proj: Project = { id: "p1", name: "app", path: "/r/app", created_at: 0, icon: "rocket", color: "#7fd1a8", default_agent: null };
const wts = [
  { path: "/r/app", branch: "main", head: null, is_main: true, locked: false },
  { path: "/r/wt-feat", branch: "feat", head: null, is_main: false, locked: false },
];
const thread = (id: string, worktree_path: string, state = "idle") => ({
  id, project_id: "p1", worktree_path, agent: "claude", title: id, agent_session_id: null, state, created_at: 0,
});

function setup(threads = [thread("t1", "/r/wt-feat")]) {
  const m = mockApi({
    [M.PROJECT_LIST]: () => [proj],
    [M.WORKTREE_LIST]: () => wts,
    [M.THREAD_LIST]: () => threads,
    [M.AGENT_STATUS]: () => [],
  });
  const off = installActivity(m.api);
  render(<ApiProvider api={m.api}><Sidebar selection={null} onSelect={() => {}} /></ApiProvider>);
  return { ...m, off };
}

beforeEach(() => resetActivity());

describe("activity", () => {
  it("detecta subagente e pergunta final", () => {
    expect(isBackgroundTool("Task", "{}")).toBe(true);
    expect(isBackgroundTool("Bash", '{"command":"x","run_in_background": true}')).toBe(true);
    expect(isBackgroundTool("Bash", '{"command":"ls"}')).toBe(false);
    expect(endsWithQuestion("Posso seguir?")).toBe(true);
    expect(endsWithQuestion("Feito.")).toBe(false);
  });

  it("deriva o status pelo ciclo do turno", () => {
    const t = { id: "x", state: "running" as const };
    handleNotification(M.EV_THREAD_STATE, { thread_id: "x", state: "running" });
    expect(threadStatus(t)).toBe("working");
    handleNotification(M.EV_THREAD_EVENT, { thread_id: "x", event: { type: "tool_use", name: "Task", input: "{}" } });
    expect(threadStatus(t)).toBe("background");
    handleNotification(M.EV_THREAD_EVENT, { thread_id: "x", event: { type: "text", text: "Qual opção prefere?" } });
    handleNotification(M.EV_THREAD_STATE, { thread_id: "x", state: "idle" });
    expect(threadStatus({ id: "x", state: "idle" })).toBe("attention");
    handleNotification(M.EV_THREAD_STATE, { thread_id: "x", state: "running" });
    handleNotification(M.EV_THREAD_EVENT, { thread_id: "x", event: { type: "text", text: "Pronto." } });
    handleNotification(M.EV_THREAD_STATE, { thread_id: "x", state: "idle" });
    expect(threadStatus({ id: "x", state: "idle" })).toBe("done");
  });
});

describe("Sidebar", () => {
  it("mostra ações rápidas, sem a caixa de caminho", async () => {
    setup();
    expect(screen.getByRole("button", { name: /Nova thread/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Novo projeto/ })).toBeInTheDocument();
    expect(screen.queryByLabelText("Caminho do repositório")).toBeNull();
    // assinaturas e configurações vivem no trilho de navegação, não no painel
    expect(screen.queryByRole("button", { name: "Configurações" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Limites de/ })).toBeNull();
    await screen.findByText("app");
  });

  it("mostra status da worktree e recolhe todos os projetos", async () => {
    const m = setup();
    await screen.findByText("feat");
    act(() => {
      m.emit({ method: M.EV_THREAD_STATE, params: { thread_id: "t1", state: "running" } });
    });
    const feat = screen.getByText("feat").closest(".item")! as HTMLElement;
    await waitFor(() => expect(within(feat).getByRole("img", { name: "Trabalhando" })).toBeInTheDocument());

    await userEvent.click(screen.getByRole("button", { name: "Recolher todos os projetos" }));
    expect(screen.queryByText("feat")).toBeNull();
    // recolhido, o projeto mostra o status agregado
    expect(screen.getByRole("img", { name: "Trabalhando" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Expandir todos os projetos" }));
    expect(screen.getByText("feat")).toBeInTheDocument();
    m.off();
  });

  it("menu do projeto executa a ação sem recolher a linha", async () => {
    const m = setup();
    await screen.findByText("feat");
    await userEvent.click(screen.getByRole("button", { name: "Ações do projeto app" }));
    await userEvent.keyboard("{Enter}");
    expect(await screen.findByRole("dialog", { name: "Agentes do projeto app" })).toBeInTheDocument();
    expect(screen.getByText("feat")).toBeInTheDocument();
    m.off();
  });
});

describe("NewProjectDialog", () => {
  it("usa o nome da pasta por padrão e envia ícone, cor e agente", async () => {
    let sent: any = null;
    const m = mockApi({ [M.PROJECT_ADD]: (p) => { sent = p; return { ...proj, ...p }; } });
    const onCreated = vi.fn();
    render(<ApiProvider api={m.api}><NewProjectDialog onClose={() => {}} onCreated={onCreated} /></ApiProvider>);
    await userEvent.type(screen.getByLabelText("Pasta do projeto"), "/home/eu/meu-app");
    expect(screen.getByLabelText("Nome")).toHaveValue("meu-app");
    await userEvent.click(screen.getByRole("button", { name: "Ícone code" }));
    await userEvent.click(screen.getByRole("button", { name: "Cor #e56458" }));
    await userEvent.selectOptions(screen.getByLabelText("Modelo de IA padrão"), "codex");
    await userEvent.click(screen.getByRole("button", { name: "Importar projeto" }));
    await waitFor(() => expect(onCreated).toHaveBeenCalled());
    expect(sent).toEqual({ path: "/home/eu/meu-app", name: "meu-app", icon: "code", color: "#e56458", default_agent: "codex" });
  });

  it("extrai o nome da pasta", () => {
    expect(folderName("/a/b/proj/")).toBe("proj");
    expect(folderName("C:\\x\\y")).toBe("y");
  });
});

describe("NavRail", () => {
  const usage = { input_tokens: 0, output_tokens: 0, cost_usd: 0, turns: 0 };
  const subs = () => mockApi({
    [M.AGENT_STATUS]: () => [{ agent: "claude", installed: true, binary_path: "/b", version: "1", logged_in: true, usage }],
    [M.AGENT_LIMITS]: () => [{
      agent: "claude", plan: "pro", updated_at: 0, error: null, weekly: null,
      five_hour: { used_percent: 20, window_minutes: 300, resets_at: null },
    }],
  });

  it("marca a seção ativa e troca de seção ao clicar", async () => {
    const onView = vi.fn();
    const { api } = subs();
    render(<ApiProvider api={api}><NavRail view="home" onView={onView} /></ApiProvider>);
    expect(screen.getByRole("button", { name: "Início" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "Tarefas" })).not.toHaveAttribute("aria-current");
    await userEvent.click(screen.getByRole("button", { name: "Tarefas" }));
    expect(onView).toHaveBeenCalledWith("tasks");
  });

  it("mostra os limites das assinaturas e abre as configurações", async () => {
    const { api } = subs();
    const onView = vi.fn();
    render(<ApiProvider api={api}><NavRail view="tasks" onView={onView} /></ApiProvider>);
    expect(screen.getByRole("button", { name: "Tarefas" })).toHaveAttribute("aria-current", "page");
    const rings = await screen.findByRole("button", { name: "Limites de Claude" });
    expect(rings).toHaveAttribute("data-side-tip", "Claude · 5h 80%");
    await userEvent.click(screen.getByRole("button", { name: "Configurações" }));
    expect(onView).toHaveBeenCalledWith("settings");
  });
});
