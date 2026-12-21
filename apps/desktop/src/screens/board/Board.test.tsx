import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createDemoBackend, type DemoBackend } from "../../api/demo";
import { setBackend } from "../../api";
import { Toaster } from "../../components/Toast";
import { nav } from "../../nav";
import { initStore } from "../../store";
import { BoardScreen } from "./BoardScreen";
import { choose } from "../../test/dropdown";

let demo: DemoBackend;
async function open(opts: { task?: string; newTask?: boolean; before?: (d: DemoBackend) => void } = {}) {
  demo = createDemoBackend({ now: 1_700_000_000_000 });
  opts.before?.(demo);
  setBackend(demo);
  const store = initStore(demo);
  await store.start();
  nav.openBoard(opts.task ?? null);
  nav.setNewTask(!!opts.newTask);
  render(<BoardScreen />);
  await screen.findByRole("heading", { name: "Quadro" });
  await act(async () => {}); // overlays wait one effect for the app root
}
afterEach(() => { cleanup(); demo.dispose(); });
beforeEach(() => vi.restoreAllMocks());

const card = (title: string) => screen.getByText(title).closest("button") as HTMLElement;
const column = (name: string) => screen.getByRole("region", { name });
const drag = (title: string, to: string, onto?: string) => {
  fireEvent.dragStart(card(title));
  const target = onto ? card(onto) : column(to);
  fireEvent.dragOver(target);
  fireEvent.drop(target);
};
const thread = async (id: string) => {
  const t = (await demo.snapshot()).threads.find((x) => x.id === id);
  if (!t) throw new Error(id);
  return t;
};

describe("board columns", () => {
  it("shows the summary, the columns with counts and hints, and hides merged tasks", async () => {
    await open();
    expect(screen.getByText("4 agentes trabalhando, 4 tarefas esperam você.")).toBeTruthy();
    expect(within(column("Backlog")).getByText("Não executa")).toBeTruthy();
    expect(within(column("To do")).getByText("2")).toBeTruthy();
    expect(screen.queryByText("Atualizar Next.js")).toBeNull();
    expect(within(column("Searching")).getByRole("button", { name: "Modelo de Searching" }).textContent).toContain("GPT-6.2 Sol, Médio");
  });

  it("marks the account of a task and of a column with its color, always beside its nickname", async () => {
    await open();
    const marks = [...document.querySelectorAll<HTMLElement>(".bd-card .acct-tag")];
    expect(marks.length).toBeGreaterThan(0);
    for (const m of marks) {
      expect(m.querySelector(".acct-mark")).toBeTruthy();
      expect(m.textContent).not.toBe("");
    }
    const chip = within(column("Searching")).getByRole("button", { name: "Modelo de Searching" });
    expect(chip.querySelector('.acct-mark[data-color="orange"]')).toBeTruthy();
    expect(chip.title).toContain("ana@example.com");
  });

  it("filters by project", async () => {
    await open();
    choose(screen.getByRole("combobox", { name: "Projeto" }), "app-mobile");
    expect(screen.queryByText("Cupom por categoria")).toBeNull();
    expect(screen.getByText("Tela de login lenta")).toBeTruthy();
  });

  it("saves the column model for the filtered project, or for the default when all are shown", async () => {
    await open();
    const update = vi.spyOn(demo, "updateBoard");
    const pick = async () => {
      fireEvent.click(screen.getByRole("button", { name: "Modelo de Review" }));
      fireEvent.click(within(await screen.findByRole("dialog", { name: "Modelo de Review" })).getByRole("button", { name: /^Sonnet 5.5/ }));
      fireEvent.keyDown(screen.getByRole("dialog", { name: "Modelo de Review" }), { key: "Escape" });
    };
    await pick();
    expect(update.mock.calls[0]?.[0]).toBeNull();
    expect(update.mock.calls[0]?.[1]?.stages.review?.selection).toMatchObject({ model: "sonnet" });
    choose(screen.getByRole("combobox", { name: "Projeto" }), "loja-web");
    await pick();
    expect(update.mock.calls[1]?.[0]).toBe("loja-web");
  });
});

describe("moving tasks", () => {
  it("moves forward without asking, and never into Done", async () => {
    await open();
    const move = vi.spyOn(demo, "moveTask");
    drag("Limite de tentativas no cartão", "Review");
    expect(move).toHaveBeenCalledWith("limite", "review", undefined);
    move.mockClear();
    drag("Cupom por categoria", "Done");
    expect(move).not.toHaveBeenCalled();
  });

  it("going back asks first when there is output to discard, and discards only after confirming", async () => {
    await open();
    const move = vi.spyOn(demo, "moveTask");
    // "login" has a PR: moving it back to Implementation throws it away.
    drag("Tela de login lenta", "Implementation");
    const dialog = await screen.findByRole("dialog", { name: /Voltar a tarefa para Implementation/ });
    expect(move).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancelar" }));
    expect(move).not.toHaveBeenCalled();
    drag("Tela de login lenta", "Implementation");
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Voltar a tarefa" }));
    expect(move).toHaveBeenCalledWith("login", "implementation", undefined);
  });

  it("going back with nothing to discard moves at once", async () => {
    await open();
    const move = vi.spyOn(demo, "moveTask");
    drag("Checkout com Pix", "Backlog"); // pix has a worktree: asks
    expect(screen.queryByRole("dialog")).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    drag("Limite de tentativas no cartão", "To do"); // nothing produced yet
    expect(move).toHaveBeenCalledWith("limite", "todo", expect.any(Number));
  });

  it("reorders To do: the position is the midpoint between the neighbours", async () => {
    await open();
    const move = vi.spyOn(demo, "moveTask").mockResolvedValue(); // the board stays as it is between the two drops
    const [boleto, notif] = [await thread("boleto"), await thread("notif")];
    drag("Notificação de entrega", "To do", "Testes do módulo de boletos"); // dropped on the upper half of the first card
    expect(move).toHaveBeenCalledWith("notif", "todo", boleto.position - 1);
    move.mockClear();
    drag("Limite de tentativas no cartão", "To do", "Notificação de entrega");
    expect(move).toHaveBeenCalledWith("limite", "todo", (boleto.position + notif.position) / 2);
  });

  it("the Stage select in the side panel is the keyboard alternative", async () => {
    await open({ task: "cupom" });
    const move = vi.spyOn(demo, "moveTask");
    choose(screen.getByRole("combobox", { name: "Etapa" }), "Implementation");
    expect(move).toHaveBeenCalledWith("cupom", "implementation", undefined);
  });
});

describe("side panel", () => {
  it("plan: approves, or asks for a change with the typed text", async () => {
    await open({ task: "filtro" });
    expect(screen.getByRole("dialog", { name: "Filtro de preço na busca" })).toBeTruthy();
    expect(screen.getByText("Plano do Opus 5.5")).toBeTruthy();
    const change = screen.getByRole("button", { name: "Pedir mudança" }) as HTMLButtonElement;
    expect(change.disabled).toBe(true);
    const request = vi.spyOn(demo, "requestPlanChange");
    fireEvent.change(screen.getByPlaceholderText(/deixe o filtro no topo/), { target: { value: "  filtro no topo " } });
    fireEvent.click(change);
    await waitFor(() => expect(request).toHaveBeenCalledWith("filtro", "filtro no topo"));
    expect(nav.get().taskId).toBeNull();
  });

  it("plan: Aprovar e implementar", async () => {
    await open({ task: "filtro" });
    const approve = vi.spyOn(demo, "approvePlan");
    fireEvent.click(screen.getByRole("button", { name: "Aprovar e implementar" }));
    await waitFor(() => expect(approve).toHaveBeenCalledWith("filtro"));
  });

  it("PR: shows checks and loads a file diff only when expanded", async () => {
    let diff = vi.fn();
    await open({ task: "login", before: (d) => { diff = vi.spyOn(d, "prFileDiff"); } });
    expect(screen.getByText("PR 184 para main")).toBeTruthy();
    await screen.findByText("const padrao = paisDaRegiao(regiao)", { exact: false });
    expect(diff).toHaveBeenCalledTimes(1); // the first file, as in the prototype
    fireEvent.click(screen.getByRole("button", { name: /CampoTelefone/ }));
    await waitFor(() => expect(diff).toHaveBeenCalledTimes(2));
  });

  it("PR: Devolver sends the optional text", async () => {
    await open({ task: "login" });
    const ret = vi.spyOn(demo, "returnTask");
    fireEvent.click(screen.getByRole("button", { name: "Devolver" }));
    fireEvent.change(screen.getByPlaceholderText(/teste novo/), { target: { value: "cobre o caso vazio" } });
    fireEvent.click(screen.getByRole("button", { name: "Devolver" }));
    await waitFor(() => expect(ret).toHaveBeenCalledWith("login", "cobre o caso vazio"));
  });

  it("PR: Mesclar closes the panel, and a merge error stays in the panel", async () => {
    await open({ task: "login" });
    const merge = vi.spyOn(demo, "mergePr").mockRejectedValueOnce(new Error("conflito com a main"));
    fireEvent.click(screen.getByRole("button", { name: "Mesclar na main" }));
    expect((await screen.findByRole("alert")).textContent).toBe("conflito com a main");
    expect(nav.get().taskId).toBe("login");
    fireEvent.click(screen.getByRole("button", { name: "Mesclar na main" }));
    await waitFor(() => expect(merge).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(nav.get().taskId).toBeNull());
  });

  it("a task Review stopped shows what the review said and what is left to check by hand", async () => {
    await open({ task: "bancos" });
    const panel = screen.getByRole("dialog", { name: "Integração com bancos (Pluggy)" });
    expect(within(panel).getByText("Parou após 3 voltas de revisão")).toBeTruthy();
    expect(within(panel).getByText(/O código de sincronização está certo/)).toBeTruthy();
    const points = within(panel).getByRole("region", { name: "Pontos em aberto" });
    expect(within(points).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "Falta um teste para a renovação do token expirado.",
      "A tela de erro mostra a mensagem do provedor sem traduzir.",
    ]);
    const manual = within(panel).getByRole("region", { name: "Para verificar à mão" });
    expect(within(manual).getAllByRole("listitem")).toHaveLength(3);
    expect(within(manual).getByText(/conta real do Pluggy/)).toBeTruthy();
    // Both ways out are there: another round, or taking the task on.
    expect(within(panel).getByRole("button", { name: "Retomar" })).toBeTruthy();
    expect(within(panel).getByRole("button", { name: "Aprovar mesmo assim" })).toBeTruthy();
  });

  it("Aprovar mesmo assim asks first, lists the open points and says a PR will open; Cancelar changes nothing", async () => {
    await open({ task: "bancos" });
    const approve = vi.spyOn(demo, "approveReview");
    fireEvent.click(screen.getByRole("button", { name: "Aprovar mesmo assim" }));
    const ask = await screen.findByRole("dialog", { name: "Aprovar mesmo assim?" });
    expect(within(ask).getByText(/devolveu esta tarefa 3 vezes e ainda não aprovou/)).toBeTruthy();
    expect(within(ask).getByText(/um PR é aberto com os pontos em aberto da revisão listados nele/)).toBeTruthy();
    expect(within(ask).getByText("Falta um teste para a renovação do token expirado.")).toBeTruthy();
    expect(within(ask).getByText("A tela de erro mostra a mensagem do provedor sem traduzir.")).toBeTruthy();
    expect(within(ask).getByText("O PR também vai listar as 3 verificações para fazer à mão.")).toBeTruthy();
    expect(approve).not.toHaveBeenCalled();
    fireEvent.click(within(ask).getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog", { name: "Aprovar mesmo assim?" })).toBeNull();
    expect(screen.getByRole("dialog", { name: "Integração com bancos (Pluggy)" })).toBeTruthy();
    expect(approve).not.toHaveBeenCalled();
    expect((await thread("bancos")).stage).toBe("review");
  });

  it("confirming approves once, closes the panel and the task moves to Done with its PR", async () => {
    await open({ task: "bancos" });
    const approve = vi.spyOn(demo, "approveReview");
    fireEvent.click(screen.getByRole("button", { name: "Aprovar mesmo assim" }));
    const ask = await screen.findByRole("dialog", { name: "Aprovar mesmo assim?" });
    const confirm = within(ask).getByRole("button", { name: "Aprovar e abrir o PR" });
    fireEvent.click(confirm);
    // A second click while it goes on does nothing.
    expect((confirm as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(confirm);
    await waitFor(() => expect(nav.get().taskId).toBeNull());
    expect(approve).toHaveBeenCalledTimes(1);
    expect(approve).toHaveBeenCalledWith("bancos");
    const task = await thread("bancos");
    expect(task.stage).toBe("done");
    expect(task.pr?.state).toBe("open");
  });

  it("a refusal stays in the dialog and the button works again", async () => {
    await open({ task: "bancos" });
    const approve = vi.spyOn(demo, "approveReview").mockRejectedValueOnce(new Error("o worktree tem mudanças sem commit"));
    fireEvent.click(screen.getByRole("button", { name: "Aprovar mesmo assim" }));
    const ask = await screen.findByRole("dialog", { name: "Aprovar mesmo assim?" });
    fireEvent.click(within(ask).getByRole("button", { name: "Aprovar e abrir o PR" }));
    expect((await within(ask).findByRole("alert")).textContent).toBe("o worktree tem mudanças sem commit");
    expect(nav.get().taskId).toBe("bancos");
    fireEvent.click(within(ask).getByRole("button", { name: "Aprovar e abrir o PR" }));
    await waitFor(() => expect(approve).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(nav.get().taskId).toBeNull());
  });

  it("no other state offers Aprovar mesmo assim", async () => {
    await open({ task: "repasse" });
    expect(screen.queryByRole("button", { name: "Aprovar mesmo assim" })).toBeNull();
    cleanup();
    demo.dispose();
    await open({ task: "login" });
    expect(screen.queryByRole("button", { name: "Aprovar mesmo assim" })).toBeNull();
  });

  it("PR: lists the manual checks of an approved review, and says when it was approved anyway", async () => {
    await open({ task: "login" });
    const manual = screen.getByRole("region", { name: "Para verificar à mão" });
    expect(within(manual).getByText("Medir o tempo de abertura da tela em um aparelho Android antigo.")).toBeTruthy();
    expect(screen.queryByText(/você aprovou mesmo assim/)).toBeNull();
    cleanup();
    demo.dispose();
    await open({ task: "bancos" });
    await act(async () => demo.approveReview("bancos"));
    nav.setTask("bancos");
    expect(await screen.findByText(/A revisão não aprovou este PR e você aprovou mesmo assim/)).toBeTruthy();
  });

  it("a failed task offers Retomar", async () => {
    await open({ task: "repasse" });
    const resume = vi.spyOn(demo, "resumeThread");
    fireEvent.click(screen.getByRole("button", { name: "Retomar" }));
    await waitFor(() => expect(resume).toHaveBeenCalledWith("repasse"));
  });

  it("a task the user stopped offers Retomar", async () => {
    await open({ task: "pix" });
    expect(screen.queryByRole("button", { name: "Retomar" })).toBeNull(); // it is working
    await act(async () => demo.stopThread("pix"));
    const resume = vi.spyOn(demo, "resumeThread");
    fireEvent.click(await screen.findByRole("button", { name: "Retomar" }));
    await waitFor(() => expect(resume).toHaveBeenCalledWith("pix"));
  });

  it("PR: a returned task whose publish was stopped offers Retomar, not Mesclar", async () => {
    await open({ task: "login" });
    expect(screen.getByRole("button", { name: "Mesclar na main" })).toBeTruthy();
    await act(async () => demo.stopThread("login"));
    const resume = vi.spyOn(demo, "resumeThread");
    const retomar = await screen.findByRole("button", { name: "Retomar" });
    expect(screen.queryByRole("button", { name: "Mesclar na main" })).toBeNull();
    fireEvent.click(retomar);
    await waitFor(() => expect(resume).toHaveBeenCalledWith("login"));
  });

  it("PR: a task that is publishing the new version of its PR does not offer Mesclar", async () => {
    await open({ task: "login" });
    expect(screen.getByRole("button", { name: "Mesclar na main" })).toBeTruthy();
    // Returned to work: the stage is Done again while the app pushes the new commits.
    await act(async () => demo.resumeThread("login"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Mesclar na main" })).toBeNull());
    expect(screen.queryByRole("button", { name: "Devolver" })).toBeNull();
  });

  it("a task that waits in the queue or works can be stopped from the panel, which stays open", async () => {
    await open({ task: "notif" }); // queued in To do
    const stop = vi.spyOn(demo, "stopThread");
    fireEvent.click(screen.getByRole("button", { name: "Parar" }));
    await waitFor(() => expect(stop).toHaveBeenCalledWith("notif"));
    expect(nav.get().taskId).toBe("notif");
    // Stopped, it offers Retomar instead.
    expect(await screen.findByRole("button", { name: "Retomar" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Parar" })).toBeNull();
  });

  it("a task that is publishing its new version can be stopped", async () => {
    await open({ task: "login" });
    await act(async () => demo.resumeThread("login"));
    expect(await screen.findByRole("button", { name: "Parar" })).toBeTruthy();
  });

  it("a task whose repository is not ready says what is missing and offers Retomar", async () => {
    await open({
      task: "notif",
      before: (d) => {
        const real = d.snapshot;
        vi.spyOn(d, "snapshot").mockImplementation(async () => {
          const snap = await real();
          return { ...snap, threads: snap.threads.map((t) => (t.id === "notif" ? { ...t, status: "needs_you" as const, note: { type: "not_ready" as const, missing: "remote" as const } } : t)) };
        });
      },
    });
    expect(within(screen.getByRole("dialog")).getByText(/não tem um remoto/)).toBeTruthy();
    const resume = vi.spyOn(demo, "resumeThread");
    fireEvent.click(screen.getByRole("button", { name: "Retomar" }));
    await waitFor(() => expect(resume).toHaveBeenCalledWith("notif"));
  });

  it("a task that waits for a permission can go automatic, and any task can go back to asking", async () => {
    await open({
      task: "pix",
      before: (d) => {
        const real = d.snapshot;
        vi.spyOn(d, "snapshot").mockImplementation(async () => {
          const snap = await real();
          return { ...snap, threads: snap.threads.map((t) => (t.id === "pix" ? { ...t, status: "needs_you" as const, note: { type: "waiting_permission" as const }, permission: "ask" as const } : t)) };
        });
      },
    });
    const panel = screen.getByRole("dialog", { name: "Checkout com Pix" });
    expect(within(panel).getByText("O agente pediu permissão")).toBeTruthy();
    const set = vi.spyOn(demo, "setThreadPermission");
    const auto = within(panel).getByRole("button", { name: "Modo automático" });
    expect(auto.title).toBe("Não perguntar mais nesta conversa");
    fireEvent.click(auto);
    expect(set).toHaveBeenCalledWith("pix", "full");
    const select = within(panel).getByRole("combobox", { name: "Permissão" });
    choose(select, "Edita sem perguntar");
    expect(set).toHaveBeenLastCalledWith("pix", "auto_edit");
  });

  it("a merged task whose folder was kept stays on the board and says where the folder is", async () => {
    const path = "/home/dev/.apex/worktrees/loja-web/atualiza-next";
    await open({
      task: "next",
      before: (d) => {
        const real = d.snapshot;
        vi.spyOn(d, "snapshot").mockImplementation(async () => {
          const snap = await real();
          return { ...snap, threads: snap.threads.map((t) => (t.id === "next" ? { ...t, note: { type: "worktree_kept" as const, path }, worktree: path } : t)) };
        });
      },
    });
    expect(within(column("Done")).getByText("Atualizar Next.js")).toBeTruthy();
    expect(within(column("Done")).getByText(/Pasta mantida/)).toBeTruthy(); // the card
    const panel = screen.getByRole("dialog", { name: "Atualizar Next.js" });
    expect(within(panel).getByText(new RegExp(path))).toBeTruthy();
    expect(within(panel).queryByRole("button", { name: /Mesclar/ })).toBeNull();
    expect(within(panel).queryByRole("combobox", { name: "Etapa" })).toBeNull();
    fireEvent.click(within(panel).getByRole("button", { name: "Abrir thread" }));
    expect(nav.get()).toMatchObject({ screen: "threads", threadId: "next" });
  });

  it("the merge toast says when the folder was kept", async () => {
    const path = "/home/dev/.apex/worktrees/app-mobile/login-lento";
    await open({ task: "login" });
    render(<Toaster />);
    vi.spyOn(demo, "mergePr").mockResolvedValue();
    const real = demo.snapshot;
    vi.spyOn(demo, "snapshot").mockImplementation(async () => {
      const snap = await real();
      return { ...snap, threads: snap.threads.map((t) => (t.id === "login" ? { ...t, status: "done" as const, note: { type: "worktree_kept" as const, path } } : t)) };
    });
    fireEvent.click(screen.getByRole("button", { name: "Mesclar na main" }));
    await waitFor(() => expect(nav.get().taskId).toBeNull());
    expect(await screen.findByText(/PR 184 mesclado.*pasta/)).toBeTruthy();
  });

  it("refreshes the PR on open", async () => {
    let refresh = vi.fn();
    await open({ task: "login", before: (d) => { refresh = vi.spyOn(d, "prRefresh"); } });
    expect(refresh).toHaveBeenCalledWith("login");
  });
});

describe("new task", () => {
  it("needs a title, and sends the project, the text and only the models that changed", async () => {
    await open({ newTask: true });
    const create = vi.spyOn(demo, "createTask");
    const queue = screen.getByRole("button", { name: "Colocar na fila" }) as HTMLButtonElement;
    expect(queue.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Título"), { target: { value: "  Exportar PDF " } });
    fireEvent.change(screen.getByLabelText("O que precisa ser feito"), { target: { value: "Relatório mensal" } });
    const form = screen.getByRole("dialog", { name: "Nova tarefa" });
    fireEvent.click(within(form).getByRole("button", { name: "Modelo de Review" }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Modelo de Review" })).getByRole("button", { name: /^Sonnet 5.5/ }));
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Modelo de Review" }), { key: "Escape" });
    fireEvent.click(queue);
    await waitFor(() => expect(create).toHaveBeenCalled());
    expect(create).toHaveBeenCalledWith({
      projectId: "loja-web", title: "Exportar PDF", description: "Relatório mensal", queue: true,
      stageModels: { review: { accountId: "ct", model: "sonnet", effort: "medium" } },
    });
  });

  it("Guardar no backlog sends queue false and no model", async () => {
    await open({ newTask: true });
    const create = vi.spyOn(demo, "createTask");
    fireEvent.change(screen.getByLabelText("Título"), { target: { value: "Ideia" } });
    fireEvent.click(screen.getByRole("button", { name: "Guardar no backlog" }));
    await waitFor(() => expect(create).toHaveBeenCalledWith({ projectId: "loja-web", title: "Ideia", description: "", queue: false, stageModels: {} }));
  });
});

describe("without a board config", () => {
  it("shows a friendly state with a button to the settings", async () => {
    await open();
    cleanup();
    const snap = await demo.snapshot();
    vi.spyOn(demo, "snapshot").mockResolvedValue({ ...snap, accounts: [], board: null });
    await initStore(demo).start();
    render(<BoardScreen />);
    expect(screen.getByText("Conecte uma conta para usar o quadro")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Nova tarefa" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Abrir as configurações" }));
    expect(nav.get().screen).toBe("settings");
  });
});
