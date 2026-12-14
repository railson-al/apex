import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M } from "../../lib/protocol";
import { hasUnsaved, setDirty, confirmDiscard } from "../../lib/unsaved";
import { RightPanel } from "../right-panel/RightPanel";
import { ConfirmHost } from "../common/ConfirmHost";
import { EditorSplit } from "../right-panel/EditorSplit";
import { OpenFileProvider } from "../../lib/openFile";

/** Painel direito + área central com o editor em split, como no App. */
function Workspace() {
  return (
    <ApiProvider api={api()}>
      <ConfirmHost />
      <OpenFileProvider>
        <EditorSplit root="/r"><div>chat</div></EditorSplit>
        <RightPanel root="/r" />
      </OpenFileProvider>
    </ApiProvider>
  );
}

vi.mock("@uiw/react-codemirror", () => ({
  default: ({ value, onChange }: { value: string; onChange: (v: string) => void }) => (
    <textarea aria-label="editor" value={value} onChange={(e) => onChange(e.target.value)} />
  ),
}));

function api() {
  return mockApi({
    [M.GIT_STATUS]: () => ({ branch: "main", upstream: null, ahead: 0, behind: 0, changes: [] }),
    [M.GIT_LOG]: () => [],
    [M.FS_TREE]: () => [{ name: "a.txt", path: "a.txt", is_dir: false }, { name: "b.txt", path: "b.txt", is_dir: false }],
    [M.FS_READ]: (p: { path: string }) => `conteúdo ${p.path}`,
  }).api;
}

afterEach(() => { setDirty("x", false); vi.restoreAllMocks(); });

describe("edições não salvas", () => {
  it("abrem ao lado do chat e sobrevivem à troca de aba", async () => {
    render(<Workspace />);
    await userEvent.click(screen.getByRole("tab", { name: "Arquivos" }));
    await userEvent.click(await screen.findByText("a.txt"));
    const ed = await screen.findByLabelText("editor");
    expect(screen.getByText("chat")).toBeInTheDocument(); // split: chat continua visível
    await userEvent.type(ed, " editado");
    await userEvent.click(screen.getByRole("tab", { name: "Git" }));
    expect(screen.getByLabelText("editor")).toHaveValue("conteúdo a.txt editado");
    expect(hasUnsaved()).toBe(true);
  });

  it("pede confirmação ao trocar de arquivo e mantém o atual se recusado", async () => {
    render(<Workspace />);
    await userEvent.click(screen.getByRole("tab", { name: "Arquivos" }));
    await userEvent.click(await screen.findByText("a.txt"));
    await userEvent.type(await screen.findByLabelText("editor"), "!");
    await userEvent.click(screen.getByText("b.txt"));
    await userEvent.click(await screen.findByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByLabelText("editor")).toHaveValue("conteúdo a.txt!");

    await userEvent.click(screen.getByText("b.txt"));
    await userEvent.click(await screen.findByRole("button", { name: "Descartar" }));
    await waitFor(() => expect(screen.getByLabelText("editor")).toHaveValue("conteúdo b.txt"));
    expect(hasUnsaved()).toBe(false);
  });

  it("confirmDiscard só pergunta quando há alterações", async () => {
    render(<ConfirmHost />);
    expect(await confirmDiscard()).toBe(true);
    setDirty("x", true);
    const answer = confirmDiscard();
    await screen.findByRole("dialog", { name: "Descartar alterações?" });
    await userEvent.keyboard("{Escape}");
    expect(await answer).toBe(false);
    expect(hasUnsaved()).toBe(true);
  });
});

describe("aviso ao fechar a janela", () => {
  async function setup(confirmResult: boolean) {
    const { installCloseGuard } = await import("../../lib/closeGuard");
    let handler: ((e: { preventDefault(): void }) => void | Promise<void>) | undefined;
    const win = { onCloseRequested: async (h: typeof handler) => { handler = h; return () => {}; } };
    const confirmFn = vi.fn().mockResolvedValue(confirmResult);
    await installCloseGuard(win as never, confirmFn);
    const preventDefault = vi.fn();
    await handler!({ preventDefault });
    return { confirmFn, preventDefault };
  }

  it("mantém a janela aberta se o usuário recusar", async () => {
    const { confirmFn, preventDefault } = await setup(false);
    expect(confirmFn).toHaveBeenCalledWith(expect.objectContaining({ title: "Fechar o Asaf?" }));
    expect(preventDefault).toHaveBeenCalled();
  });

  it("fecha se o usuário confirmar", async () => {
    const { preventDefault } = await setup(true);
    expect(preventDefault).not.toHaveBeenCalled();
  });

  it("fecha sem perguntar quando não há alterações", async () => {
    const { installCloseGuard } = await import("../../lib/closeGuard");
    let handler: ((e: { preventDefault(): void }) => void | Promise<void>) | undefined;
    await installCloseGuard({ onCloseRequested: async (h) => { handler = h as never; return () => {}; } });
    const preventDefault = vi.fn();
    await handler!({ preventDefault });
    expect(preventDefault).not.toHaveBeenCalled();
  });
});
