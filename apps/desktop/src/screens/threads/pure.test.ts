import { describe, expect, it } from "vitest";
import { projects, threads } from "../../api/demoData";
import type { ToolCall } from "../../types";
import { groupThreads } from "./grouping";
import { isWebUrl } from "./external";
import { parseMarkdown } from "./markdown";
import { summarizeTools } from "./toolSummary";

const call = (id: string, kind: ToolCall["activity"]["kind"], target: string, status: ToolCall["status"] = "done", added: number | null = null, removed: number | null = null): ToolCall => ({ id, activity: { kind, target }, status, added, removed });

describe("grouping", () => {
  const all = threads(1_700_000_000_000);
  it("groups by project in store order and leaves the backlog to the board", () => {
    const g = groupThreads(all, projects(), "project");
    expect(g.map((x) => [x.key, x.items.length])).toEqual([["loja-web", 4], ["api-pagamentos", 4], ["app-mobile", 2]]);
    expect(g[0]?.items.map((x) => x.id)).toEqual(["pix", "filtro", "cupom", "next"]);
  });
  it("keeps a project without threads, so a new project can be used", () => {
    const g = groupThreads(all, [...projects(), { id: "novo", name: "novo", path: "/x", trusted: true, allowedAccounts: null }], "project");
    expect(g.at(-1)).toMatchObject({ key: "novo", items: [] });
  });
  it("groups by status in the prototype's order and drops empty groups", () => {
    const g = groupThreads(all, projects(), "status");
    expect(g.map((x) => [x.key, x.items.length])).toEqual([["needs_you", 2], ["failed", 1], ["running", 4], ["queued", 2], ["done", 1]]);
    expect(groupThreads(all.filter((x) => x.status === "done"), projects(), "status").map((x) => x.key)).toEqual(["done"]);
  });
  it("does not reorder when a thread is updated", () => {
    const touched = all.map((x) => (x.id === "cupom" ? { ...x, updatedAt: x.updatedAt + 1e9 } : x));
    expect(groupThreads(touched, projects(), "project")[0]?.items.map((x) => x.id)).toEqual(["pix", "filtro", "cupom", "next"]);
  });
});

describe("tool summary", () => {
  it("counts files for read and edit, calls for the rest, and sums the edit lines", () => {
    const rows = summarizeTools([
      ...["a/1.ts", "a/2.ts", "b/3.ts"].map((p, i) => call(`r${i}`, "read", p)),
      call("e1", "edit", "x.ts", "done", 10, 2), call("e2", "edit", "y.ts", "done", 5, 1), call("e3", "edit", "x.ts", "done", 1, 0),
      call("c1", "command", "pnpm test"), call("c2", "command", "ls"),
    ]);
    expect(rows.map((r) => [r.kind, r.count, r.added, r.removed])).toEqual([["read", 3, 0, 0], ["edit", 2, 16, 3], ["command", 2, 0, 0]]);
    expect(rows[0]?.detail).toBe("a, b");
  });
  it("shows failures and leaves running calls to the live line", () => {
    const rows = summarizeTools([call("1", "command", "make", "failed"), call("2", "command", "ls"), call("3", "edit", "z.ts", "running")]);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ kind: "command", count: 2, failed: 1 });
  });
});

describe("markdown", () => {
  it("parses blocks and inline marks", () => {
    const b = parseMarkdown("# Title\n\nSome **bold** and `code`.\n\n- one\n- two\n\n```ts\nlet a = 1;\n```");
    expect(b.map((x) => x.kind)).toEqual(["h", "p", "ul", "code"]);
  });
  it("tolerates an unterminated fence while streaming", () => {
    expect(parseMarkdown("```\nabc").map((x) => x.kind)).toEqual(["code"]);
  });
  it("only http and https are links", () => {
    expect(isWebUrl("https://a.dev/x")).toBe(true);
    expect(isWebUrl("http://a.dev")).toBe(true);
    for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "//evil", "x"]) expect(isWebUrl(bad)).toBe(false);
  });
});
