import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M } from "../../lib/protocol";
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

  it("pede o diff do lado certo ao clicar no arquivo", async () => {
    const { api, calls } = mockApi({
      [M.GIT_STATUS]: () => ({ branch: "main", upstream: null, ahead: 0, behind: 0, changes: [{ path: "src/x.ts", code: "M " }, { path: "y.md", code: " M" }] }),
      [M.GIT_LOG]: () => [],
      [M.GIT_DIFF]: () => "+novo\n-velho",
    });
    render(<ApiProvider api={api}><GitPane root="/r" /></ApiProvider>);
    await userEvent.click(await screen.findByTitle("src/x.ts"));
    expect(await screen.findByText("+novo")).toBeInTheDocument();
    expect(calls.find((c) => c.method === M.GIT_DIFF)?.params).toEqual({ root: "/r", file: "src/x.ts", staged: true });
    await userEvent.click(screen.getByTitle("y.md"));
    expect(calls.filter((c) => c.method === M.GIT_DIFF).at(-1)?.params).toEqual({ root: "/r", file: "y.md", staged: false });
  });
});

describe("RightPanel", () => {
  it("abas são ícones com nome acessível, na ordem Git, Explorer, Terminal, PRs", () => {
    const { api } = mockApi({});
    render(<ApiProvider api={api}><RightPanel root={null} /></ApiProvider>);
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("aria-label"))).toEqual(["Git", "Explorer", "Terminal", "Pull requests"]);
    expect(tabs.every((t) => t.textContent === "")).toBe(true);
    expect(tabs.map((t) => t.getAttribute("data-tip"))).toEqual(["Git", "Explorer", "Terminal", "Pull requests"]);
  });
});
