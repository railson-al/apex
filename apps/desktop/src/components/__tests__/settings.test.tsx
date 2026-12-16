import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../../App";
import { loadRunOptions, resetModelCache, saveRunOptions } from "../../lib/agentCaps";
import { ApiProvider } from "../../lib/api";
import { DEFAULT_PREFS, getPrefs, setPrefs } from "../../lib/prefs";
import { M, type RunOptions, type Settings } from "../../lib/protocol";
import { applyTheme } from "../../lib/theme";
import type { SettingsSection } from "../../lib/settingsNav";
import { mockApi } from "../../test/mockApi";
import { SettingsPage } from "../settings/SettingsPage";
import { RunOptionsBar } from "../threads/RunOptionsBar";

const settings: Settings = {
  default_agent: "claude", theme: "dark", worktree_root: "/wt",
  pipeline: { max_concurrent: 2, max_review_attempts: 3, stages: {} },
};

beforeEach(() => { localStorage.clear(); resetModelCache(); });

function openPage(section: SettingsSection, set: (p: Settings) => unknown = (p) => p) {
  const m = mockApi({ [M.SETTINGS_GET]: () => settings, [M.SETTINGS_SET]: set });
  const view = render(<ApiProvider api={m.api}><SettingsPage section={section} onSection={() => {}} onClose={() => {}} /></ApiProvider>);
  const saves = () => m.calls.filter((c) => c.method === M.SETTINGS_SET).map((c) => c.params as Settings);
  return { ...view, saves };
}

describe("Configurações", () => {
  it("sair da página envia a mudança que ainda não foi salva", async () => {
    const { saves, unmount } = openPage("general");
    fireEvent.change(await screen.findByLabelText("Pasta das worktrees"), { target: { value: "/nova" } });
    expect(saves()).toHaveLength(0);
    unmount();
    await waitFor(() => expect(saves()).toEqual([{ ...settings, worktree_root: "/nova" }]));
  });

  it("mostra a falha ao salvar e reenvia", async () => {
    let fail = true;
    const { saves } = openPage("general", (p) => { if (fail) throw new Error("caiu"); return p; });
    await userEvent.selectOptions(await screen.findByLabelText("Agente padrão"), "codex");
    expect(await screen.findByRole("alert")).toHaveTextContent("Não foi possível salvar");
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Tentar de novo" }));
    expect(await screen.findByText("Salvo")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(saves().at(-1)!.default_agent).toBe("codex");
  });

  it("campo numérico fora da faixa avisa e não vira preferência", async () => {
    openPage("editor");
    const size = screen.getByLabelText("Tamanho da fonte do editor");
    await userEvent.clear(size);
    await userEvent.type(size, "99");
    expect(screen.getByRole("alert")).toHaveTextContent("10 a 24");
    expect(getPrefs().editorFontSize).toBe(DEFAULT_PREFS.editorFontSize);
    await userEvent.clear(size);
    await userEvent.type(size, "16");
    expect(getPrefs().editorFontSize).toBe(16);
  });

  it("abre num diálogo sobre a tela atual, que continua montada", async () => {
    const { api } = mockApi({ [M.SETTINGS_GET]: () => settings, [M.PROJECT_LIST]: () => [] });
    render(<ApiProvider api={api}><App /></ApiProvider>);
    const home = screen.getByRole("heading", { name: "Apex" });
    await userEvent.click(screen.getByRole("button", { name: "Configurações" }));
    expect(screen.getByRole("heading", { name: "Geral" })).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Configurações" })).toContainElement(document.activeElement as HTMLElement);
    await userEvent.click(screen.getByRole("button", { name: "Aparência" }));
    expect(screen.getByRole("heading", { name: "Aparência" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Fechar configurações" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(home).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Configurações" })).toHaveFocus();
  });
});

describe("sidebar e abas do topo", () => {
  it("a árvore de projetos e o Ctrl+B valem também em Tarefas", async () => {
    const { api } = mockApi({ [M.SETTINGS_GET]: () => settings, [M.PROJECT_LIST]: () => [] });
    render(<ApiProvider api={api}><App /></ApiProvider>);
    await userEvent.click(screen.getByRole("button", { name: "Tarefas" }));
    const tree = screen.getByRole("complementary", { name: "Projetos" });
    expect(tree).toBeInTheDocument();
    fireEvent.keyDown(window, { ctrlKey: true, code: "KeyB" });
    expect(screen.queryByRole("complementary", { name: "Projetos" })).toBeNull();
    expect(tree).toBeInTheDocument(); // escondida, não desmontada
    fireEvent.keyDown(window, { ctrlKey: true, code: "KeyB" });
  });

  it("Esc fecha só o diálogo de cima", async () => {
    const { api } = mockApi({ [M.SETTINGS_GET]: () => settings, [M.PROJECT_LIST]: () => [] });
    setPrefs({ editorWrap: !DEFAULT_PREFS.editorWrap });
    render(<ApiProvider api={api}><App /></ApiProvider>);
    await userEvent.click(screen.getByRole("button", { name: "Configurações" }));
    await userEvent.click(screen.getByRole("button", { name: "Sistema" }));
    await userEvent.click(screen.getByRole("button", { name: "Restaurar padrões" }));
    expect(screen.getAllByRole("dialog")).toHaveLength(2);
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Configurações" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("as abas das threads moram na faixa do topo", async () => {
    const project = { id: "p1", name: "app", path: "/r/app", created_at: 0, icon: null, color: null, default_agent: null };
    const { api } = mockApi({
      [M.SETTINGS_GET]: () => settings, [M.PROJECT_LIST]: () => [project],
      [M.WORKTREE_LIST]: () => [{ path: "/r/app", branch: "main", head: null, is_main: true, locked: false }],
      [M.THREAD_LIST]: () => [{ id: "t1", project_id: "p1", worktree_path: "/r/app", agent: "claude", title: "Olá", agent_session_id: null, state: "idle", created_at: 0 }],
    });
    render(<ApiProvider api={api}><App /></ApiProvider>);
    await userEvent.click(await screen.findByText("main"));
    const tab = await screen.findByRole("button", { name: /Olá$/, current: true });
    expect(document.getElementById("titlebar-tabs")).toContainElement(tab);
  });
});

describe("preferências", () => {
  it("ignora valores malformados", () => {
    localStorage.setItem("apex.prefs", JSON.stringify({ textSize: "gigante", editorFontSize: 500, favorites: [1, { agent: "x" }], agentDefaults: { claude: 3 }, editorWrap: true }));
    expect(getPrefs()).toEqual({ ...DEFAULT_PREFS, editorWrap: true });
    localStorage.setItem("apex.prefs", "{quebrado");
    expect(getPrefs()).toEqual(DEFAULT_PREFS);
  });

  it("o padrão do agente vale só para thread sem opções próprias", () => {
    setPrefs({ agentDefaults: { claude: { model: "claude-sonnet-5-5", effort: "high" } } });
    expect(loadRunOptions("nova", "claude")).toEqual({ model: "claude-sonnet-5-5", effort: "high", permission_mode: "auto" });
    // "Modelo padrão" escolhido de propósito não volta ao modelo das Configurações
    saveRunOptions("t", { effort: "low", permission_mode: "auto" });
    expect(loadRunOptions("t", "claude")).toEqual({ effort: "low", permission_mode: "auto" });
  });

  it("tema do sistema resolve para claro ou escuro", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    applyTheme("system");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(localStorage.getItem("apex.theme")).toBe("system");
    vi.unstubAllGlobals();
    applyTheme("dark");
  });
});

describe("seletor de modelo", () => {
  function openPicker(value: RunOptions = { effort: "medium", permission_mode: "auto" }) {
    const onChange = vi.fn();
    const { api } = mockApi({});
    render(<ApiProvider api={api}><RunOptionsBar agent="claude" value={value} onChange={onChange} /></ApiProvider>);
    return onChange;
  }
  const open = () => userEvent.click(screen.getByRole("button", { name: "Modelo" }));

  it("Ctrl+número escolhe, setas navegam a partir da busca e Esc devolve o foco", async () => {
    const onChange = openPicker();
    await open();
    expect(screen.getByRole("textbox", { name: "Buscar modelos…" })).toHaveFocus();
    await userEvent.keyboard("{ArrowDown}{ArrowDown}");
    expect(screen.getByRole("menuitemradio", { name: "Opus 5.5" })).toHaveFocus();
    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(screen.getByRole("textbox", { name: "Buscar modelos…" })).toHaveFocus();
    await userEvent.keyboard("{Control>}3{/Control}");
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ model: "claude-sonnet-5-5" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await open();
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "Modelo" })).toHaveFocus();
  });

  it("favoritos ganham aba própria; outras assinaturas ficam bloqueadas na thread", async () => {
    const onChange = openPicker();
    await open();
    expect(screen.getByRole("tab", { name: "Codex" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Favoritar Opus 5.5" }));
    await userEvent.click(screen.getByRole("tab", { name: "Favoritos" }));
    const items = screen.getAllByRole("menuitemradio");
    expect(items.map((i) => i.getAttribute("data-v"))).toEqual(["claude-opus-5-5"]);
    await userEvent.click(items[0]);
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ model: "claude-opus-5-5" }));
  });

  it("modo rápido liga e desliga", async () => {
    const onChange = openPicker();
    await open();
    await userEvent.click(screen.getByRole("radio", { name: "Rápido" }));
    expect(onChange).toHaveBeenCalledWith({ effort: "medium", permission_mode: "auto", fast: true });
  });
});
