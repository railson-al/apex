import { afterEach, describe, expect, it, vi } from "vitest";
import type { CoreEvent } from "../types";
import { BACKEND_METHODS } from "./backend";
import { createDemoBackend } from "./demo";

afterEach(() => vi.useRealTimers());

describe("demo backend", () => {
  it("implements every method of the Backend interface", () => {
    const demo = createDemoBackend();
    for (const name of BACKEND_METHODS) expect(typeof demo[name], name).toBe("function");
  });

  it("has the prototype's data", async () => {
    const s = await createDemoBackend().snapshot();
    expect(s.projects.map((p) => p.name)).toEqual(["loja-web", "api-pagamentos", "app-mobile"]);
    expect(s.accounts).toHaveLength(5);
    expect(s.accounts.every((a) => a.provider === "claude" || a.provider === "codex")).toBe(true);
    expect(s.threads).toHaveLength(13); // the 11 threads of the sidebar plus 2 backlog tasks
    expect(s.threads.filter((t) => t.stage !== null && t.pr?.state !== "merged")).toHaveLength(12); // the board
    expect(s.threads.find((t) => t.id === "login")?.pr?.number).toBe(184);
    expect(s.board?.stages.searching?.reserve?.model).toBe("astra");
    expect(s.settings.language).toBe("pt-BR");
  });

  it("starts from the URL query", async () => {
    const s = await createDemoBackend({ search: "?theme=dark&group=status&details=all&lang=en" }).snapshot();
    expect(s.settings).toMatchObject({ theme: "dark", groupBy: "status", language: "en", cardFields: ["model", "account", "branch", "worktree"] });
  });

  it("pages items and answers git, files, pull request and terminal calls", async () => {
    const demo = createDemoBackend();
    expect(await demo.threadItems("pix", null, 2)).toHaveLength(2);
    expect((await demo.threadItems("pix", 3, 50)).map((i) => i.seq)).toEqual([1, 2]);
    expect((await demo.gitStatus("pix")).files).toHaveLength(4);
    expect((await demo.fileDiff("pix", "app/api/pix/route.ts")).lines[0]).toEqual({ kind: "added", text: "export async function POST(req) {" });
    expect((await demo.listDir("pix", "")).map((e) => e.name)).toEqual(["app", "components", "lib", "scripts", "package.json", "pnpm-lock.yaml", "tsconfig.json", "Dockerfile", ".env.example", ".gitignore", "README.md"]);
    expect((await demo.listDir("pix", "lib/pagamentos"))[0]).toMatchObject({ name: "webhook.ts", change: "modified" });
    expect((await demo.prRefresh("login"))?.title).toContain("países");
    expect(await demo.prRefresh("pix")).toBeNull();
    await demo.commit("pix", "x");
    expect((await demo.gitStatus("pix")).files).toEqual([]);

    const out: string[] = [];
    vi.useFakeTimers();
    demo.subscribe((e) => e.type === "terminal_output" && out.push(e.data));
    const id = await demo.terminalOpen("pix", 80, 24);
    await vi.runAllTimersAsync();
    expect(out.join("")).toContain("Tests  23 passed");
    await demo.terminalWrite(id, "ls\r");
    expect(out.join("")).toContain("Protótipo: comando não executado.");
  });

  it("simulates a reply: a working note at once, then the answer streamed", async () => {
    vi.useFakeTimers();
    const demo = createDemoBackend();
    const events: CoreEvent[] = [];
    demo.subscribe((e) => events.push(e));
    await demo.sendMessage("cupom", "Também vale para o frete?");

    expect(events.map((e) => e.type)).toEqual(["item", "thread"]);
    const note = events.at(-1);
    expect(note?.type === "thread" && note.thread.note).toEqual({ type: "working", activity: { kind: "read", target: "sua mensagem" } });

    await vi.advanceTimersByTimeAsync(1600);
    expect(events.at(-1)).toMatchObject({ type: "item", item: { body: { type: "agent", text: "Entendi. " } } });
    await vi.advanceTimersByTimeAsync(300);
    const deltas = events.filter((e) => e.type === "text_delta");
    expect(deltas.map((d) => d.type === "text_delta" && d.text).join("")).toBe("Vou incluir isso nesta etapa.");
    expect(events.at(-1)).toMatchObject({ type: "thread", thread: { note: { type: "working", activity: null } } });
    demo.dispose();
  });

  it("moves the board: approving a plan starts Implementation, stopping marks the thread", async () => {
    const demo = createDemoBackend();
    const seen: CoreEvent[] = [];
    demo.subscribe((e) => seen.push(e));
    await demo.approvePlan("filtro");
    const thread = seen.findLast((e) => e.type === "thread");
    expect(thread).toMatchObject({ thread: { stage: "implementation", status: "running" } });
    await demo.stopThread("filtro");
    expect(seen.at(-1)).toMatchObject({ thread: { status: "needs_you", note: { type: "stopped_by_user" } } });
    await demo.mergePr("login");
    expect(seen.at(-1)).toMatchObject({ thread: { status: "done", pr: { state: "merged" } } });
  });

  it("approving a task that Review stopped opens its PR and says so in the conversation; any other task refuses", async () => {
    const demo = createDemoBackend({ now: 1_700_000_000_000 });
    const seen: CoreEvent[] = [];
    demo.subscribe((e) => seen.push(e));
    await expect(demo.approveReview("pix")).rejects.toThrow(/not waiting/);
    await demo.approveReview("bancos");
    const task = (await demo.snapshot()).threads.find((t) => t.id === "bancos");
    expect(task).toMatchObject({ stage: "done", status: "needs_you", note: { type: "pr_open" }, review: { verdict: "approved_anyway" } });
    expect(task?.pr?.state).toBe("open");
    expect(seen.some((e) => e.type === "item" && e.item.body.type === "approved_anyway")).toBe(true);
    await expect(demo.approveReview("bancos")).rejects.toThrow(/not waiting/);
  });

  it("a model picked in a task is kept for the stage its next run starts in, as the engine does", async () => {
    const demo = createDemoBackend();
    const picked = { accountId: "cp", model: "sonnet", effort: "low" };
    const stageModels = async (id: string) => (await demo.snapshot()).threads.find((t) => t.id === id)?.stageModels;
    await demo.setThreadSelection("login", picked); // in Done: a message returns the task to Implementation
    expect(await stageModels("login")).toEqual({ implementation: picked });
    await demo.setThreadSelection("filtro", picked); // waiting for the plan
    expect(await stageModels("filtro")).toEqual({ planning: picked });
    const loose = await demo.createThread({ projectId: "loja-web", selection: picked, permission: "ask", text: "oi", workspace: { type: "current", branch: null } });
    await demo.setThreadSelection(loose.id, { ...picked, model: "opus" }); // a loose thread keeps only its selection
    expect(await stageModels(loose.id)).toEqual({});
  });

  it("reads usage for subscriptions, refuses keys, and updates a program", async () => {
    const demo = createDemoBackend({ now: 1_700_000_000_000, actionDelayMs: 0 });
    expect((await demo.accountUsage("ct")).windows.map((w) => w.kind.type)).toEqual(["five_hours", "week", "week_of_model"]);
    await expect(demo.accountUsage("gm")).rejects.toThrow(/API key/);
    await expect(demo.accountUsage("nobody")).rejects.toThrow();
    const events: CoreEvent[] = [];
    demo.subscribe((e) => events.push(e));
    expect(await demo.updateProgram("codex")).toEqual({ before: "codex-cli 0.9.0", after: "codex-cli 0.179.0" });
    expect(events).toEqual([{ type: "reload" }]);
    expect((await demo.snapshot()).programs.find((p) => p.name === "codex")?.version).toBe("codex-cli 0.179.0");
    expect(await demo.updateProgram("codex")).toEqual({ before: "codex-cli 0.179.0", after: "codex-cli 0.179.0" });
    await expect(demo.refreshModels(null)).resolves.toBeUndefined();
  });
});
