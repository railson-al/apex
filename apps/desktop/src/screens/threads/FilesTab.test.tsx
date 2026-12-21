import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../../api";
import { initStore } from "../../store";
import { fakeBackend } from "../../test/fakeBackend";
import type { DirEntry } from "../../types";
import { FilesTab } from "./FilesTab";

/** Holds what the panel holds, so the tab behaves as it does there. */
function Harness() {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const seeded = useRef(false);
  return <FilesTab threadId="pix" tree={{ open, setOpen, seeded, selected, setSelected }} />;
}

type ListDir = (id: string, path: string) => Promise<DirEntry[]>;

async function mount(opts: { listDir?: (real: ListDir) => ListDir; ready?: string | RegExp } = {}) {
  const fake = fakeBackend();
  if (opts.listDir) fake.backend.listDir = opts.listDir(fake.backend.listDir.bind(fake.backend));
  setBackend(fake.backend);
  await initStore(fake.backend).start();
  render(<Harness />);
  await screen.findByRole("treeitem", { name: opts.ready ?? /^webhook\.ts/ });
  return fake;
}

const item = (name: string | RegExp) => screen.getByRole("treeitem", { name });
const selected = () => screen.queryAllByRole("treeitem").filter((r) => r.getAttribute("aria-selected") === "true").map((r) => r.getAttribute("data-path"));
const expanded = () => screen.queryAllByRole("treeitem").filter((r) => r.getAttribute("aria-expanded") === "true").map((r) => r.getAttribute("data-path"));
const key = (el: HTMLElement, k: string) => fireEvent.keyDown(el, { key: k });

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("file tree", () => {
  it("is a tree with levels, expanded state and one tabbable row, and opens the first folders", async () => {
    await mount();
    const tree = screen.getByRole("tree", { name: "Arquivos do projeto" });
    expect(within(tree).getAllByRole("treeitem").length).toBeGreaterThan(10);
    expect(item("app").getAttribute("aria-level")).toBe("1");
    expect(item("app").getAttribute("aria-expanded")).toBe("true");
    expect(item("pix").getAttribute("aria-level")).toBe("3");
    expect(item(/^package\.json/).getAttribute("aria-expanded")).toBeNull();
    expect(item("app").getAttribute("aria-posinset")).toBe("1");
    const tabbable = screen.getAllByRole("treeitem").filter((r) => r.tabIndex === 0);
    expect(tabbable.map((r) => r.getAttribute("data-path"))).toEqual(["app"]);
    expect(selected()).toEqual([]);
  });

  it("draws one icon per kind of file and an open or closed folder", async () => {
    await mount();
    const kind = (name: string | RegExp) => item(name).querySelector("[data-kind]")?.getAttribute("data-kind");
    expect(kind(/^webhook\.ts/)).toBe("typescript");
    expect(kind("estilo.css")).toBe("css");
    expect(kind("seed.py")).toBe("python");
    expect(kind("pnpm-lock.yaml")).toBe("lock");
    expect(kind(".gitignore")).toBe("config");
    expect(kind("README.md")).toBe("markdown");
    expect(item("app").querySelector(".fk-folder")).not.toBeNull();
    expect(item("app").querySelector("[data-kind]")).toBeNull();
    // the folder's own icon follows its state
    const open = item("app").querySelector(".fk-folder path")?.getAttribute("d");
    fireEvent.click(item("app"));
    expect(item("app").querySelector(".fk-folder path")?.getAttribute("d")).not.toBe(open);
  });

  it("selects one row at a time, on click, and a click on a folder also opens or closes it", async () => {
    await mount();
    fireEvent.click(item("seed.py"));
    expect(selected()).toEqual(["scripts/seed.py"]);
    fireEvent.click(item("scripts"));
    expect(selected()).toEqual(["scripts"]);
    expect(item("scripts").getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("treeitem", { name: "seed.py" })).toBeNull();
    fireEvent.click(item("scripts"));
    expect(item("scripts").getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("treeitem", { name: "seed.py" })).toBeTruthy();
  });

  it("moves with the arrow keys, Home and End, and the focus follows the selection", async () => {
    await mount();
    item("app").focus();
    key(item("app"), "ArrowDown");
    expect(selected()).toEqual(["app/api"]);
    expect(document.activeElement).toBe(item("api"));
    expect(item("api").tabIndex).toBe(0);
    expect(item("app").tabIndex).toBe(-1);
    key(item("api"), "ArrowUp");
    expect(selected()).toEqual(["app"]);
    key(item("app"), "End");
    expect(selected()).toEqual(["README.md"]);
    expect(document.activeElement).toBe(item("README.md"));
    key(item("README.md"), "Home");
    expect(selected()).toEqual(["app"]);
  });

  it("Right opens a folder and then goes to its first child; Left goes to the parent and closes", async () => {
    await mount();
    fireEvent.click(item("lib")); // closes it
    key(item("lib"), "ArrowRight");
    expect(item("lib").getAttribute("aria-expanded")).toBe("true");
    expect(selected()).toEqual(["lib"]);
    key(item("lib"), "ArrowRight");
    expect(selected()).toEqual(["lib/pagamentos"]);
    key(item("pagamentos"), "ArrowRight");
    key(item("pagamentos"), "ArrowRight");
    expect(selected()).toEqual(["lib/pagamentos/webhook.ts"]);
    key(item(/^webhook\.ts/), "ArrowLeft");
    expect(selected()).toEqual(["lib/pagamentos"]);
    key(item("pagamentos"), "ArrowLeft");
    expect(item("pagamentos").getAttribute("aria-expanded")).toBe("false");
    expect(selected()).toEqual(["lib/pagamentos"]);
  });

  it("Enter and Space open or close a folder, and ignore shortcuts with a modifier", async () => {
    await mount();
    key(item("scripts"), "Enter");
    expect(item("scripts").getAttribute("aria-expanded")).toBe("false");
    key(item("scripts"), " ");
    expect(item("scripts").getAttribute("aria-expanded")).toBe("true");
    fireEvent.keyDown(item("scripts"), { key: "ArrowDown", ctrlKey: true });
    expect(selected()).toEqual(["scripts"]); // Enter and Space selected it; Ctrl+Down did nothing
  });

  it("closing a folder that holds the selection moves the selection to the folder", async () => {
    await mount();
    fireEvent.click(item("seed.py"));
    fireEvent.click(item("scripts"));
    expect(selected()).toEqual(["scripts"]);
  });
});

describe("a change opens its diff", () => {
  it("shows the diff of a changed file instead of the tree, with a way back that keeps the tree as it was", async () => {
    const { backend } = await mount();
    const diff = vi.spyOn(backend, "fileDiff");
    fireEvent.click(item("lib")); // close lib, open it again: a state the tree must keep
    fireEvent.click(item("lib"));
    fireEvent.click(item("pedidos"));
    fireEvent.click(item(/^webhook\.ts/));
    expect(diff).toHaveBeenCalledWith("pix", "lib/pagamentos/webhook.ts");
    const view = screen.getByRole("region", { name: "Mudanças em webhook.ts" });
    await waitFor(() => expect(within(view).getAllByText(/confirmar/).length).toBeGreaterThan(0));
    expect(view.querySelector(".diff-row.removed")).not.toBeNull();
    expect(screen.getByRole("tree", { hidden: true }).closest("[hidden]")).not.toBeNull();
    expect(document.activeElement).toBe(within(view).getByRole("button", { name: "Voltar para os arquivos" }));

    fireEvent.click(within(view).getByRole("button", { name: "Voltar para os arquivos" }));
    expect(screen.queryByRole("region", { name: /Mudanças em/ })).toBeNull();
    expect(screen.getByRole("tree").closest("[hidden]")).toBeNull();
    expect(selected()).toEqual(["lib/pagamentos/webhook.ts"]);
    expect(item("pedidos").getAttribute("aria-expanded")).toBe("false");
    expect(item("pagamentos").getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(item(/^webhook\.ts/));
  });

  it("opens with Enter and closes with Escape", async () => {
    const { backend } = await mount();
    const diff = vi.spyOn(backend, "fileDiff");
    key(item(/^route\.ts/), "Enter");
    const view = screen.getByRole("region", { name: "Mudanças em route.ts" });
    expect(diff).toHaveBeenCalledWith("pix", "app/api/pix/route.ts");
    key(view, "Escape");
    expect(screen.queryByRole("region", { name: /Mudanças em/ })).toBeNull();
    expect(document.activeElement).toBe(item(/^route\.ts/));
  });

  it("only selects a file that has no change", async () => {
    const { backend } = await mount();
    const diff = vi.spyOn(backend, "fileDiff");
    fireEvent.click(item("page.tsx"));
    key(item("page.tsx"), "Enter");
    expect(diff).not.toHaveBeenCalled();
    expect(selected()).toEqual(["app/checkout/page.tsx"]);
    expect(screen.queryByRole("region", { name: /Mudanças em/ })).toBeNull();
  });

  it("says so when the file has no diff to show, and reads it again when the files change", async () => {
    const { backend, emit } = await mount();
    const diff = vi.spyOn(backend, "fileDiff").mockResolvedValue({ path: "x", binary: false, lines: [], truncated: false });
    fireEvent.click(item(/^webhook\.ts/));
    expect(await screen.findByText("Nenhuma mudança neste arquivo.")).toBeTruthy();
    expect(diff).toHaveBeenCalledTimes(1);
    act(() => emit({ type: "files_changed", thread_id: "pix" }));
    await waitFor(() => expect(diff).toHaveBeenCalledTimes(2));
  });
});

describe("collapse and expand", () => {
  it("collapses every folder at once and moves a hidden selection to its top-level folder", async () => {
    await mount();
    fireEvent.click(item("seed.py"));
    expect(expanded().length).toBeGreaterThan(3);
    fireEvent.click(screen.getByRole("button", { name: "Recolher tudo" }));
    expect(expanded()).toEqual([]);
    expect(screen.queryByRole("treeitem", { name: "seed.py" })).toBeNull();
    expect(selected()).toEqual(["scripts"]);
    expect((screen.getByRole("button", { name: "Recolher tudo" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("expands the folders already loaded again without asking the engine for them", async () => {
    const { backend } = await mount();
    const before = expanded();
    fireEvent.click(screen.getByRole("button", { name: "Recolher tudo" }));
    const dir = vi.spyOn(backend, "listDir");
    fireEvent.click(screen.getByRole("button", { name: "Expandir" }));
    expect(expanded().sort()).toEqual([...before].sort());
    expect(dir).not.toHaveBeenCalled();
  });

  it("loads a bounded number of folders, one level deeper, and skips node_modules and dotfolders", async () => {
    const dir = (path: string): DirEntry => ({ name: path.split("/").at(-1) ?? path, path, isDir: true, change: null });
    const names = Array.from({ length: 30 }, (_, i) => `d${String(i).padStart(2, "0")}`);
    const { backend } = await mount({
      ready: "d00",
      listDir: () => async (_id, path) => (path === "" ? ["node_modules", ".github", ...names].map(dir) : names.includes(path) ? [dir(`${path}/sub`)] : []),
    });
    const at = (path: string) => document.querySelector(`[data-path="${path}"]`);
    // the first visit opened the first dozen
    expect(expanded()).toEqual(names.slice(0, 12));
    const load = vi.spyOn(backend, "listDir");
    fireEvent.click(screen.getByRole("button", { name: "Expandir" }));
    await waitFor(() => expect(at("d11/sub")?.getAttribute("aria-expanded")).toBe("true"));
    expect(load.mock.calls.map(([, path]) => path).sort()).toEqual(names.slice(0, 12).map((n) => `${n}/sub`));
    expect(at("d12")?.getAttribute("aria-expanded")).toBe("false");
    expect(at("node_modules")?.getAttribute("aria-expanded")).toBe("false");
    expect(at(".github")?.getAttribute("aria-expanded")).toBe("false");
  });
});

describe("refreshing", () => {
  it("keeps the selection, the open folders and the focus when the files change", async () => {
    const { backend, emit } = await mount();
    fireEvent.click(item("seed.py"));
    const before = expanded();
    const dir = vi.spyOn(backend, "listDir");
    act(() => emit({ type: "files_changed", thread_id: "pix" }));
    await waitFor(() => expect(dir).toHaveBeenCalledWith("pix", ""));
    await waitFor(() => expect(dir).toHaveBeenCalledWith("pix", "scripts"));
    expect(selected()).toEqual(["scripts/seed.py"]);
    expect(expanded()).toEqual(before);
  });

  it("ignores the files of another thread", async () => {
    const { backend, emit } = await mount();
    const dir = vi.spyOn(backend, "listDir");
    act(() => emit({ type: "files_changed", thread_id: "outra" }));
    expect(dir).not.toHaveBeenCalled();
  });
});
