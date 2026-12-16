import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Commit, type FileChange, type RepoStatus } from "../../lib/protocol";
import { layoutGraph } from "../../lib/gitGraph";
import { OpenFileProvider } from "../../lib/openFile";
import { GitPane, splitChanges } from "../right-panel/GitPane";
import { RightPanel } from "../right-panel/RightPanel";

describe("GitPane", () => {
  it("separa staged de não staged pelo código do porcelain", () => {
    const { staged, unstaged } = splitChanges([
      { path: "a", code: "M " }, { path: "b", code: " M" }, { path: "c", code: "MM" }, { path: "d", code: "??" }, { path: "e", code: "A " },
    ]);
    expect(staged.map((c) => c.path)).toEqual(["a", "c", "e"]);
    expect(unstaged.map((c) => c.path)).toEqual(["b", "c", "d"]);
  });

  const status = (changes: FileChange[], extra: Partial<RepoStatus> = {}): RepoStatus => ({ branch: "main", upstream: "origin/main", ahead: 0, behind: 0, changes, ...extra });
  function setup(st: RepoStatus, handlers: Parameters<typeof mockApi>[0] = {}) {
    const m = mockApi({ [M.GIT_STATUS]: () => st, [M.GIT_LOG]: () => [], ...handlers });
    render(<ApiProvider api={m.api}><OpenFileProvider><GitPane root="/r" /></OpenFileProvider></ApiProvider>);
    const sent = (method: string) => m.calls.filter((c) => c.method === method).map((c) => c.params);
    return { ...m, sent };
  }
  beforeEach(() => localStorage.clear());

  it("separa conflitos dos demais", () => {
    const r = splitChanges([{ path: "a", code: "UU" }, { path: "b", code: "AA" }, { path: "c", code: " M" }]);
    expect(r.conflicts.map((c) => c.path)).toEqual(["a", "b"]);
    expect(r.staged).toEqual([]);
    expect(r.unstaged.map((c) => c.path)).toEqual(["c"]);
  });

  it("pede o diff do lado certo ao clicar no arquivo", async () => {
    const { sent } = setup(status([{ path: "src/x.ts", code: "M " }, { path: "y.md", code: " M" }]), { [M.GIT_DIFF]: () => "diff --git a b\n@@ -1 +1 @@\n+novo\n-velho\n" });
    await userEvent.click(await screen.findByTitle("src/x.ts"));
    expect(await screen.findByText("+novo")).toBeInTheDocument();
    expect(screen.queryByText(/diff --git/)).toBeNull();
    expect(sent(M.GIT_DIFF)[0]).toEqual({ root: "/r", file: "src/x.ts", staged: true });
    await userEvent.click(screen.getByTitle("y.md"));
    expect(sent(M.GIT_DIFF).at(-1)).toEqual({ root: "/r", file: "y.md", staged: false });
  });

  it("mostra o erro do diff em vez de dizer que não há diferenças", async () => {
    setup(status([{ path: "x", code: " M" }]), { [M.GIT_DIFF]: () => { throw new Error("git falhou"); } });
    await userEvent.click(await screen.findByTitle("x"));
    expect(await screen.findByRole("alert")).toHaveTextContent("git falhou");
  });

  it("prepara e retira arquivos; a renomeação leva os dois caminhos ao sair do índice", async () => {
    const st = status([{ path: "novo.ts", code: "R ", orig_path: "velho.ts" }, { path: "y", code: " M" }]);
    const { sent } = setup(st, { [M.GIT_STAGE]: () => st, [M.GIT_UNSTAGE]: () => st });
    await userEvent.click(await screen.findByRole("button", { name: "Preparar y", hidden: true }));
    expect(sent(M.GIT_STAGE)).toEqual([{ root: "/r", paths: ["y"] }]);
    await userEvent.click(screen.getByRole("button", { name: "Retirar novo.ts", hidden: true }));
    expect(sent(M.GIT_UNSTAGE)).toEqual([{ root: "/r", paths: ["velho.ts", "novo.ts"] }]);
  });

  it("só descarta depois da confirmação", async () => {
    const { sent } = setup(status([{ path: "lixo", code: "??" }]), { [M.GIT_DISCARD]: () => status([]) });
    await userEvent.click(await screen.findByRole("button", { name: "Apagar lixo", hidden: true }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancelar" }));
    expect(sent(M.GIT_DISCARD)).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Apagar lixo", hidden: true }));
    expect(screen.getByRole("dialog")).toHaveTextContent("apagado do disco");
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Apagar" }));
    expect(sent(M.GIT_DISCARD)).toEqual([{ root: "/r", paths: ["lixo"] }]);
  });

  it("exige mensagem e, sem nada preparado, avisa que o commit leva tudo", async () => {
    const { sent } = setup(status([{ path: "y", code: " M" }]), { [M.GIT_COMMIT]: () => status([]) });
    const box = screen.getByRole("textbox", { name: "Mensagem do commit" });
    await userEvent.click(await screen.findByRole("button", { name: "Commit de tudo" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Escreva uma mensagem");
    expect(box).toHaveFocus();
    await userEvent.type(box, "ajusta y{Control>}{Enter}{/Control}");
    expect(sent(M.GIT_COMMIT)).toEqual([{ root: "/r", message: "ajusta y", amend: false, all: true }]);
    expect(box).toHaveValue("");
  });

  it("com algo preparado o commit leva só o índice; se falhar, mantém a mensagem", async () => {
    const { sent } = setup(status([{ path: "x", code: "M " }, { path: "y", code: " M" }]), { [M.GIT_COMMIT]: () => { throw new Error("hook recusou"); } });
    const box = screen.getByRole("textbox", { name: "Mensagem do commit" });
    await userEvent.type(box, "x");
    await userEvent.click(await screen.findByRole("button", { name: "Commit" }));
    expect(sent(M.GIT_COMMIT)).toEqual([{ root: "/r", message: "x", amend: false, all: false }]);
    expect(await screen.findByRole("alert")).toHaveTextContent("hook recusou");
    expect(box).toHaveValue("x");
  });

  it("com conflitos, não faz commit", async () => {
    const { sent } = setup(status([{ path: "x", code: "UU" }]));
    await userEvent.type(screen.getByRole("textbox", { name: "Mensagem do commit" }), "m");
    await userEvent.click(await screen.findByRole("button", { name: "Commit de tudo" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Resolva os conflitos");
    expect(sent(M.GIT_COMMIT)).toEqual([]);
  });

  it("sem alterações, o botão sincroniza: puxa e depois envia", async () => {
    const st = status([], { ahead: 2, behind: 1 });
    const { calls } = setup(st, { [M.GIT_PULL]: () => st, [M.GIT_PUSH]: () => st });
    await userEvent.click(await screen.findByRole("button", { name: "Sincronizar ↓1 ↑2" }));
    expect(calls.map((c) => c.method).filter((m) => m === M.GIT_PULL || m === M.GIT_PUSH)).toEqual([M.GIT_PULL, M.GIT_PUSH]);
  });

  it("aceita o histórico de um daemon antigo, sem pais nem refs", async () => {
    setup(status([]), { [M.GIT_LOG]: () => [{ hash: "a", author: "Ana", date: "2026-01-01T00:00:00Z", subject: "antigo" }] });
    expect(await screen.findByText("antigo")).toBeInTheDocument();
  });

  it("guarda o rascunho da mensagem ao trocar de aba", async () => {
    const m = mockApi({ [M.GIT_STATUS]: () => status([]), [M.GIT_LOG]: () => [] });
    const ui = <ApiProvider api={m.api}><OpenFileProvider><GitPane root="/r" /></OpenFileProvider></ApiProvider>;
    const { unmount } = render(ui);
    await userEvent.type(screen.getByRole("textbox", { name: "Mensagem do commit" }), "rascunho");
    unmount();
    render(ui);
    expect(screen.getByRole("textbox", { name: "Mensagem do commit" })).toHaveValue("rascunho");
  });
});

describe("layoutGraph", () => {
  const c = (hash: string, ...parents: string[]): Commit => ({ hash, parents, author: "", date: "", subject: hash, refs: [] });
  it("história linear fica numa coluna só", () => {
    const rows = layoutGraph([c("c", "b"), c("b", "a"), c("a")]);
    expect(rows.map((r) => r.col)).toEqual([0, 0, 0]);
    expect(rows[0].top).toEqual([]);
    expect(rows[2].bottom).toEqual([]);
  });
  it("merge abre uma coluna que fecha no ancestral comum", () => {
    const rows = layoutGraph([c("m", "b", "x"), c("x", "a"), c("b", "a"), c("a")]);
    expect(rows.map((r) => r.col)).toEqual([0, 1, 0, 0]);
    expect(rows[0].bottom).toEqual([{ from: 0, to: 0, lane: 0 }, { from: 0, to: 1, lane: 1 }]);
    expect(rows[2].open).toEqual([0, 1]);
    expect(rows[3].top).toEqual([{ from: 0, to: 0, lane: 0 }, { from: 1, to: 0, lane: 1 }]);
    expect(rows[3].open).toEqual([]);
  });
});

describe("RightPanel", () => {
  it("abas têm nome acessível e só a aberta mostra o texto, na ordem Git, Explorer, Terminal, PRs", () => {
    const { api } = mockApi({});
    render(<ApiProvider api={api}><RightPanel root={null} /></ApiProvider>);
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("aria-label"))).toEqual(["Git", "Arquivos", "Terminal", "Pull requests"]);
    // só a aba aberta mostra o nome; nas outras ele vem na dica
    expect(tabs.map((t) => t.textContent)).toEqual(["Git", "", "", ""]);
    expect(tabs.map((t) => t.getAttribute("data-tip"))).toEqual([null, "Arquivos", "Terminal", "Pull requests"]);
  });
});
