import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Project, type Task, type TaskArtifact, type TaskDetailResult, type TaskThreadRef } from "../../lib/protocol";
import { ConfirmHost } from "../common/ConfirmHost";
import { TasksPage } from "../tasks/TasksPage";
import { pickFiles } from "../../lib/pickFiles";
import { taskConfigs } from "../tasks/PipelineOverrides";

vi.mock("../../lib/pickFiles", () => ({ pickFiles: vi.fn() }));
vi.mock("../../lib/openExternalUrl", () => ({ openExternalUrl: vi.fn().mockResolvedValue(undefined) }));

const proj: Project = { id: "p1", name: "app", path: "/r/app", created_at: 0, icon: "rocket", color: "#7fd1a8", default_agent: null };

function task(over: Partial<Task> & { id: string; number: number; title: string }): Task {
  return {
    project_id: "p1", description: "", base_branch: "main", priority: "medium", stage: "backlog", status: "idle",
    queue_pos: 0, branch: null, worktree_path: null, agent_config: null, review_attempts: 0, pr_number: null,
    pr_url: null, pr_state: null, error: null, created_at: 1, updated_at: 1, attachments: [], ...over,
  };
}

const LANE_NAMES = [
  "Backlog", "To Do", "Pesquisa", "Planejamento", "Aprovação", "Implementação", "Review", "Pull Request", "Done",
];

function setup(tasks: Task[] = [], extra: Record<string, (p: any) => unknown> = {}) {
  const m = mockApi({
    [M.PROJECT_LIST]: () => [proj],
    [M.TASK_LIST]: () => tasks,
    [M.GIT_BRANCHES]: () => ["main", "dev"],
    ...extra,
  });
  render(<ApiProvider api={m.api}><ConfirmHost /><TasksPage /></ApiProvider>);
  return m;
}

beforeEach(() => localStorage.clear());

/** Abre o seletor de modelo da etapa, troca para a aba da assinatura e escolhe o modelo padrão dela. */
async function pickAgent(user: ReturnType<typeof userEvent.setup>, stage: string, agent: string) {
  await user.click(await screen.findByRole("button", { name: `Modelo da etapa ${stage}` }));
  await user.click(screen.getByRole("tab", { name: agent }));
  await user.click(screen.getByRole("menuitemradio", { name: /^(Modelo padrão|Herdar agente e modelo)$/ }));
}

describe("Tasks — Fase 5", () => {
  it("mantém o filtro quando uma task é criada em outro projeto", async () => {
    const m=setup([],{
      [M.PROJECT_LIST]:()=>[proj,{...proj,id:"p2",name:"other",path:"/r/other"}],
      [M.TASK_CREATE]:(p)=>task({id:"outside",number:1,title:p.title,project_id:p.project_id}),
    });
    const user=userEvent.setup();
    await user.selectOptions(await screen.findByLabelText("Filtrar por projeto"),"p1");
    await user.click(screen.getByRole("button",{name:"Nova task"}));
    await user.type(screen.getByLabelText("Título"),"Outro projeto");
    await user.selectOptions(screen.getByLabelText("Projeto"),"p2");
    await user.click(screen.getByRole("button",{name:"Criar task"}));
    await waitFor(()=>expect(screen.queryByRole("dialog")).toBeNull());
    expect(m.calls.find(c=>c.method===M.TASK_CREATE)?.params).toMatchObject({project_id:"p2"});
    expect(screen.queryByRole("button",{name:"Outro projeto"})).toBeNull();
    expect(screen.getByLabelText("Filtrar por projeto")).toHaveValue("p1");
  });

  it("ignora overrides legados inválidos sem quebrar o editor", () => {
    expect(taskConfigs({research:{agent:"unknown",model:12},planning:null})).toEqual({});
    expect(taskConfigs({implementing:{agent:"codex",model:"custom-model"}})).toEqual({implementing:{agent:"codex",model:"custom-model"}});
  });
  it("reverte toda a ordenação otimista quando o daemon recusa o movimento", async () => {
    setup([
      task({id:"a",number:1,title:"A",queue_pos:0,created_at:10}),
      task({id:"b",number:2,title:"B",queue_pos:1,created_at:20}),
      task({id:"c",number:3,title:"C",queue_pos:2,created_at:1}),
    ],{[M.TASK_MOVE]:()=>{throw new Error("movimento recusado");}});
    const target=await screen.findByText("A");
    const dragged=screen.getByText("C").closest("article")!;const dt=dataTransfer();
    act(()=>dragged.dispatchEvent(Object.assign(new Event("dragstart",{bubbles:true}),{dataTransfer:dt})));
    act(()=>target.closest("article")!.dispatchEvent(Object.assign(new Event("drop",{bubbles:true,cancelable:true}),{dataTransfer:dt})));
    await screen.findByRole("alert");
    const region=screen.getByRole("region",{name:"Raia Backlog"});
    expect(within(region).getAllByRole("heading",{level:3}).map(h=>h.textContent)).toEqual(["A","B","C"]);
  });

  it("salva agentes por task e permite voltar à configuração herdada", async () => {
    const t=task({id:"cfg",number:1,title:"Configurar agentes"});
    const m=setup([t],{
      [M.TASK_GET]:()=>detail(t),
      "pipeline.resolve":()=>[],
      [M.TASK_UPDATE]:(p)=>({...t,agent_config:p.agent_config}),
    });
    const user=userEvent.setup();
    await user.click(await screen.findByText("Configurar agentes"));
    await user.click(screen.getByRole("button",{name:"Agentes da task"}));
    await pickAgent(user,"Implementação","Codex");
    await user.click(screen.getByRole("button",{name:"Salvar agentes da task"}));
    await waitFor(()=>expect(m.calls.find(c=>c.method===M.TASK_UPDATE)?.params).toEqual({id:"cfg",agent_config:{implementing:{agent:"codex"}}}));
    await user.click(screen.getByRole("button",{name:"Usar configuração herdada"}));
    await user.click(screen.getByRole("button",{name:"Salvar agentes da task"}));
    await waitFor(()=>expect(m.calls.filter(c=>c.method===M.TASK_UPDATE).at(-1)?.params).toEqual({id:"cfg",agent_config:null}));
  });

  it("mostra badge de checks e custo parcial sem confundir ausência de custo com zero", async () => {
    const t=task({id:"metrics",number:2,title:"Com métricas",pr_number:42,pr_state:"OPEN",pr_url:"https://github.com/acme/app/pull/42"});
    setup([{...t,usage:{input_tokens:120,output_tokens:30,cost_usd:0.012,reports:2,cost_reports:1,unreported_threads:0},
      pr_summary:{checked_at:1,mergeable:"MERGEABLE",review_decision:"REVIEW_REQUIRED",checks:[{name:"CI",status:"COMPLETED",conclusion:"FAILURE",url:""}]}}] as Task[],{[M.TASK_GET]:()=>detail(t)});
    const card=(await screen.findByText("Com métricas")).closest("article")!;
    expect(within(card).getByText(/PR #42.*Checks falharam/)).toBeInTheDocument();
    expect(within(card).getByText(/US\$.*0,0120.*parcial/)).toBeInTheDocument();
  });

  it("configura overrides do projeto pelo filtro sem alterar metadados", async () => {
    const m=setup([], {"pipeline.resolve":()=>[],"project.update_meta":(p)=>({...proj,pipeline_config:p.pipeline_config})});
    const user=userEvent.setup();
    await user.selectOptions(await screen.findByLabelText("Filtrar por projeto"),"p1");
    await user.click(screen.getByRole("button",{name:"Agentes do projeto"}));
    await pickAgent(user,"Pesquisa","Gemini");
    await user.click(screen.getByRole("button",{name:"Salvar agentes do projeto"}));
    await waitFor(()=>expect(m.calls.find(c=>c.method==="project.update_meta")?.params).toEqual({id:"p1",pipeline_config:{research:{agent:"gemini"}}}));
  });

  it("envia a configuração na criação da task em To Do", async () => {
    const m=setup([], {"pipeline.resolve":()=>[],[M.TASK_CREATE]:(p)=>task({id:"new",number:1,title:p.title,agent_config:p.agent_config,stage:p.stage})});
    const user=userEvent.setup();
    await user.click(await screen.findByRole("button",{name:"Nova task"}));
    await user.type(screen.getByLabelText("Título"),"Task configurada");
    await user.selectOptions(screen.getByLabelText("Status inicial"),"todo");
    await user.click(screen.getByRole("button",{name:"Agentes desta task"}));
    await pickAgent(user,"Pesquisa","Codex");
    await user.click(screen.getByRole("button",{name:"Criar task"}));
    await waitFor(()=>expect(m.calls.find(c=>c.method===M.TASK_CREATE)?.params).toMatchObject({stage:"todo",agent_config:{research:{agent:"codex"}}}));
  });
});

describe("TasksPage", () => {
  it("renderiza as 9 raias na ordem, sem a coluna de canceladas", async () => {
    setup();
    await screen.findByRole("region", { name: "Raia Done" });
    const lanes = screen.getAllByRole("region");
    expect(lanes.map((l) => l.getAttribute("aria-label"))).toEqual(LANE_NAMES.map((n) => `Raia ${n}`));
    expect(screen.queryByRole("region", { name: "Raia Canceladas" })).not.toBeInTheDocument();
  });

  it("mostra os cards retornados por task.list na raia correta", async () => {
    setup([
      task({ id: "t1", number: 1, title: "Criar login", stage: "research" }),
      task({ id: "t2", number: 2, title: "Revisar PR", stage: "pull_request", priority: "urgent" }),
    ]);
    const research = await screen.findByRole("region", { name: "Raia Pesquisa" });
    expect(within(research).getByText("Criar login")).toBeInTheDocument();
    expect(within(research).getByText("#1")).toBeInTheDocument();
    const pr = screen.getByRole("region", { name: "Raia Pull Request" });
    expect(within(pr).getByText("Revisar PR")).toBeInTheDocument();
    expect(within(pr).getByText("Urgente")).toBeInTheDocument();
    expect(screen.getByText("2 tasks")).toBeInTheDocument();
  });

  it("notificação task.updated move o card para outra raia", async () => {
    const m = setup([task({ id: "t1", number: 1, title: "Mover-me", stage: "backlog" })]);
    const backlog = await screen.findByRole("region", { name: "Raia Backlog" });
    expect(within(backlog).getByText("Mover-me")).toBeInTheDocument();

    act(() => {
      m.emit({ method: M.EV_TASK_UPDATED, params: { task: task({ id: "t1", number: 1, title: "Mover-me", stage: "done" }) } });
    });

    const done = screen.getByRole("region", { name: "Raia Done" });
    await waitFor(() => expect(within(done).getByText("Mover-me")).toBeInTheDocument());
    expect(within(backlog).queryByText("Mover-me")).not.toBeInTheDocument();
  });

  it("notificação task.deleted remove o card", async () => {
    const m = setup([task({ id: "t1", number: 1, title: "Some" })]);
    await screen.findByText("Some");
    act(() => m.emit({ method: M.EV_TASK_DELETED, params: { id: "t1" } }));
    await waitFor(() => expect(screen.queryByText("Some")).not.toBeInTheDocument());
  });

  it("criar pelo diálogo chama task.create com os campos certos", async () => {
    const created = task({ id: "t9", number: 9, title: "Nova feature", description: "Detalhes", stage: "todo" });
    const m = setup([], { [M.TASK_CREATE]: () => created });
    const user = userEvent.setup();

    await user.click(await screen.findByRole("button", { name: "Nova task" }));
    await user.type(screen.getByLabelText("Título"), "  Nova feature  ");
    await user.type(screen.getByLabelText("Descrição"), "Detalhes");
    await user.selectOptions(screen.getByLabelText("Status inicial"), "todo");
    // a branch base é pré-selecionada com a primeira de git.branches (a atual)
    await waitFor(() => expect(screen.getByLabelText("Branch base")).toHaveValue("main"));
    await user.click(screen.getByRole("button", { name: "Criar task" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const call = m.calls.find((c) => c.method === M.TASK_CREATE);
    expect(call?.params).toEqual({
      project_id: "p1",
      title: "Nova feature",
      description: "Detalhes",
      priority: "medium",
      stage: "todo",
      base_branch: "main",
    });
    expect(m.calls.find((c) => c.method === M.GIT_BRANCHES)?.params).toEqual({ root: "/r/app" });
    await waitFor(() => expect(screen.getByRole("region", { name: "Raia To Do" })).toHaveTextContent("Nova feature"));
  });

  it("não cria sem título", async () => {
    const m = setup();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Nova task" }));
    expect(screen.getByRole("button", { name: "Criar task" })).toBeDisabled();
    expect(m.calls.some((c) => c.method === M.TASK_CREATE)).toBe(false);
  });

  it("envia todos os anexos antes de colocar a nova task em To Do", async () => {
    vi.mocked(pickFiles).mockResolvedValue(["/tmp/spec.md"]);
    let finishAttachment!: () => void;
    const attachment = new Promise<void>((resolve) => { finishAttachment = resolve; });
    const created = task({ id: "t9", number: 9, title: "Com anexo" });
    const m = setup([], {
      [M.TASK_CREATE]: (p) => ({ ...created, stage: p.stage }),
      [M.TASK_ATTACH]: () => attachment,
      [M.TASK_GET]: () => detail(created),
      [M.TASK_MOVE]: () => ({ ...created, stage: "todo", status: "queued" }),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Nova task" }));
    await user.type(screen.getByLabelText("Título"), "Com anexo");
    await user.selectOptions(screen.getByLabelText("Status inicial"), "todo");
    await user.click(screen.getByRole("button", { name: "Adicionar anexos" }));
    await screen.findByText("spec.md");
    await user.click(screen.getByRole("button", { name: "Criar task" }));
    await waitFor(() => expect(m.calls.some((c) => c.method === M.TASK_ATTACH)).toBe(true));
    expect(m.calls.find((c) => c.method === M.TASK_CREATE)?.params).toMatchObject({ stage: "backlog" });
    expect(m.calls.some((c) => c.method === M.TASK_MOVE)).toBe(false);
    await act(async () => finishAttachment());
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_MOVE)?.params).toEqual({ id: "t9", stage: "todo" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("mantém em Backlog quando um anexo da nova task falha", async () => {
    vi.mocked(pickFiles).mockResolvedValue(["/tmp/spec.md"]);
    const m = setup([], {
      [M.TASK_CREATE]: (p) => task({ id: "t9", number: 9, title: "Anexo inválido", stage: p.stage }),
      [M.TASK_ATTACH]: () => { throw new Error("arquivo ausente"); },
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Nova task" }));
    await user.type(screen.getByLabelText("Título"), "Anexo inválido");
    await user.selectOptions(screen.getByLabelText("Status inicial"), "todo");
    await user.click(screen.getByRole("button", { name: "Adicionar anexos" }));
    await screen.findByText("spec.md");
    await user.click(screen.getByRole("button", { name: "Criar task" }));
    await screen.findByText(/não foi possível anexar/);
    expect(m.calls.find((c) => c.method === M.TASK_CREATE)?.params).toMatchObject({ stage: "backlog" });
    expect(m.calls.some((c) => c.method === M.TASK_MOVE)).toBe(false);
    expect(screen.getByRole("region", { name: "Raia Backlog" })).toHaveTextContent("Anexo inválido");
  });

  it("mover pela API chama task.move com before_id quando solto sobre um card", async () => {
    const m = setup(
      [
        task({ id: "a", number: 1, title: "Alvo", stage: "todo", queue_pos: 0 }),
        task({ id: "b", number: 2, title: "Arrastado", stage: "backlog", queue_pos: 0 }),
      ],
      { [M.TASK_MOVE]: (p) => task({ id: p.id, number: 2, title: "Arrastado", stage: p.stage, queue_pos: 0 }) },
    );
    const alvo = await screen.findByText("Alvo");
    const arrastado = screen.getByText("Arrastado").closest("article")!;
    const dt = { data: {} as Record<string, string>, effectAllowed: "", dropEffect: "", setData(k: string, v: string) { this.data[k] = v; }, getData(k: string) { return this.data[k] ?? ""; } };
    act(() => { arrastado.dispatchEvent(Object.assign(new Event("dragstart", { bubbles: true }), { dataTransfer: dt })); });
    act(() => { alvo.closest("article")!.dispatchEvent(Object.assign(new Event("drop", { bubbles: true, cancelable: true }), { dataTransfer: dt })); });
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_MOVE)?.params).toEqual({ id: "b", stage: "todo", before_id: "a" }));
  });

  it("importa as tasks antigas para o projeto escolhido e limpa a chave", async () => {
    localStorage.setItem("apex.tasks", JSON.stringify([
      { id: "l1", title: "Antiga A", lane: "todo", createdAt: 1 },
      { id: "l2", title: "Antiga B", description: "desc", lane: "review", createdAt: 2 },
    ]));
    const m = setup([], { [M.TASK_CREATE]: (p) => task({ id: p.title, number: 1, title: p.title, stage: p.stage }) });
    const user = userEvent.setup();

    await user.click(await screen.findByRole("button", { name: "Importar" }));
    await user.click(screen.getByRole("button", { name: "Confirmar importação" }));

    await waitFor(() => expect(localStorage.getItem("apex.tasks")).toBeNull());
    const creates = m.calls.filter((c) => c.method === M.TASK_CREATE).map((c) => c.params);
    expect(creates).toEqual([
      { project_id: "p1", title: "Antiga A", stage: "todo" },
      { project_id: "p1", title: "Antiga B", description: "desc", stage: "backlog" },
    ]);
    expect(screen.queryByText(/tasks? locais? antigas?/)).not.toBeInTheDocument();
  });
});

// ---- Fase 2: pipeline ----

function detail(t: Task, artifacts: TaskArtifact[] = [], threads: TaskThreadRef[] = []): TaskDetailResult {
  return { task: t, events: [], artifacts, threads };
}

function planArt(version: number, content: string): TaskArtifact {
  return { id: `plan${version}`, task_id: "t1", stage: "planning", kind: "plan", version, content, thread_id: null, created_at: version * 1000 };
}

function dataTransfer() {
  return {
    data: {} as Record<string, string>,
    effectAllowed: "",
    dropEffect: "",
    setData(k: string, v: string) { this.data[k] = v; },
    getData(k: string) { return this.data[k] ?? ""; },
  };
}

describe("TasksPage — pipeline (Fase 2)", () => {
  const awaiting = task({ id: "t1", number: 1, title: "Login OAuth", stage: "awaiting_approval", status: "waiting_human" });

  it("aprovar o plano chama task.approve (drawer abre na aba Plano)", async () => {
    const m = setup([awaiting], {
      [M.TASK_GET]: () => detail(awaiting, [planArt(1, "Plano com **etapas** claras")]),
      [M.TASK_APPROVE]: () => ({ ...awaiting, stage: "implementing", status: "queued" }),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Login OAuth"));
    expect(await screen.findByText("etapas")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Plano", selected: true })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Aprovar plano" }));
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_APPROVE)?.params).toEqual({ id: "t1" }));
  });

  it("solicitar alterações exige texto antes de chamar task.request_changes", async () => {
    const m = setup([awaiting], {
      [M.TASK_GET]: () => detail(awaiting, [planArt(1, "Plano v1")]),
      [M.TASK_REQUEST_CHANGES]: () => ({ ...awaiting, stage: "planning", status: "queued" }),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Login OAuth"));
    await user.click(await screen.findByRole("button", { name: "Solicitar alterações" }));

    const send = screen.getByRole("button", { name: "Enviar feedback" });
    const box = screen.getByLabelText("Feedback para o planejamento");
    expect(send).toBeDisabled();
    await user.type(box, "   ");
    expect(send).toBeDisabled();
    expect(m.calls.some((c) => c.method === M.TASK_REQUEST_CHANGES)).toBe(false);

    await user.type(box, "Inclua testes de expiração do token");
    await user.click(send);
    await waitFor(() =>
      expect(m.calls.find((c) => c.method === M.TASK_REQUEST_CHANGES)?.params).toEqual({
        id: "t1", feedback: "Inclua testes de expiração do token",
      }),
    );
  });

  it("soltar card em raia controlada não chama task.move e marca as raias bloqueadas", async () => {
    const m = setup([
      task({ id: "a", number: 1, title: "Arrastada", stage: "backlog" }),
      task({ id: "b", number: 2, title: "Em pesquisa", stage: "research", status: "running" }),
    ]);
    const dt = dataTransfer();
    const card = (await screen.findByText("Arrastada")).closest("article")!;
    act(() => { card.dispatchEvent(Object.assign(new Event("dragstart", { bubbles: true }), { dataTransfer: dt })); });

    const research = screen.getByRole("region", { name: "Raia Pesquisa" });
    expect(research).toHaveClass("is-locked");
    expect(screen.getByRole("region", { name: "Raia To Do" })).not.toHaveClass("is-locked");

    act(() => { research.dispatchEvent(Object.assign(new Event("drop", { bubbles: true, cancelable: true }), { dataTransfer: dt })); });
    expect(await screen.findByRole("alert")).toHaveTextContent("controlada pela pipeline");
    expect(m.calls.some((c) => c.method === M.TASK_MOVE)).toBe(false);
  });

  it("indicador do cabeçalho atualiza com o evento pipeline.status", async () => {
    const m = setup([], {
      [M.PIPELINE_STATUS]: () => ({ max_concurrent: 2, running: 0, queued: 1, active: [] }),
    });
    expect(await screen.findByText("Executando 0/2 · Na fila 1")).toBeInTheDocument();
    act(() => m.emit({ method: M.EV_PIPELINE_STATUS, params: { max_concurrent: 2, running: 2, queued: 0, active: ["t1", "t2"] } }));
    expect(await screen.findByText("Executando 2/2 · Na fila 0")).toBeInTheDocument();
  });

  it("card mostra o estado da execução (fila, executando, erro)", async () => {
    setup([
      task({ id: "q", number: 1, title: "Esperando", stage: "todo", status: "queued" }),
      task({ id: "r", number: 2, title: "Trabalhando", stage: "research", status: "running" }),
      task({ id: "e", number: 3, title: "Quebrou", stage: "planning", status: "error", error: "falha" }),
    ]);
    const card = async (t: string) => (await screen.findByText(t)).closest("article")!;
    expect(within(await card("Esperando")).getByText("Na fila")).toBeInTheDocument();
    expect(within(await card("Trabalhando")).getByText("Executando")).toBeInTheDocument();
    expect(within(await card("Quebrou")).getByText("Erro")).toBeInTheDocument();
  });

  it("erro mostra task.error com 'Tentar novamente'; cancelar pede confirmação", async () => {
    const errored = task({ id: "e", number: 3, title: "Quebrou", stage: "research", status: "error", error: "branch base não encontrada" });
    const m = setup([errored], {
      [M.TASK_GET]: () => detail(errored),
      [M.TASK_RETRY]: () => ({ ...errored, status: "queued" }),
      [M.TASK_CANCEL]: () => ({ ...errored, stage: "canceled", status: "idle" }),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Quebrou"));
    expect(await screen.findByText("branch base não encontrada")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Tentar novamente" }));
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_RETRY)?.params).toEqual({ id: "e" }));

    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    await user.click(within(screen.getByRole("dialog", { name: "Cancelar task?" })).getByRole("button", { name: "Cancelar" }));
    expect(m.calls.some((c) => c.method === M.TASK_CANCEL)).toBe(false);
    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    await user.click(within(screen.getByRole("dialog", { name: "Cancelar task?" })).getByRole("button", { name: "Cancelar task" }));
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_CANCEL)?.params).toEqual({ id: "e" }));
  });

  it("execuções mostram o log da thread em modo somente leitura", async () => {
    const running = task({ id: "x", number: 1, title: "Com execução", stage: "research", status: "running" });
    const m = setup([running], {
      [M.TASK_GET]: () => detail(running, [], [{ id: "th1", stage: "research", state: "idle", agent: "claude", created_at: 1 }]),
      [M.THREAD_MESSAGES]: () => [{ id: "m1", thread_id: "th1", role: "assistant", content: "Análise pronta", created_at: 2 }],
    });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Com execução"));
    await user.click(screen.getByRole("tab", { name: "Execuções" }));
    await user.click(await screen.findByRole("button", { name: /Pesquisa/ }));
    expect(await screen.findByText("Análise pronta")).toBeInTheDocument();
    expect(screen.queryByLabelText("Mensagem")).toBeNull();
    expect(m.calls.some((c) => c.method === M.THREAD_MESSAGES && (c.params as { id: string }).id === "th1")).toBe(true);
  });
});

describe("TasksPage — Implementação e Review (Fase 3)", () => {
  it("descobre a thread iniciada após carregar o detalhe de uma implementação", async () => {
    const t = task({ id: "t1", number: 1, title: "Implementação ao vivo", stage: "implementing", status: "running" });
    let refs: TaskThreadRef[] = [];
    const m = setup([t], { [M.TASK_GET]: () => detail(t, [], refs) });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Implementação ao vivo"));
    await user.click(screen.getByRole("tab", { name: "Execuções" }));
    await screen.findByText("Nenhuma execução ainda.");
    refs = [{ id: "th-live", stage: "implementing", state: "running", agent: "claude", created_at: 1 }];
    act(() => m.emit({ method: M.EV_THREAD_STATE, params: { thread_id: "th-live", state: "running" } }));
    expect(await screen.findByRole("button", { name: /Implementação.*Executando/ })).toBeInTheDocument();
  });

  it("exibe implementações e reviews com versões e achados preservados", async () => {
    const t = task({ id: "t1", number: 1, title: "Ciclo de correção", stage: "pull_request", status: "queued", review_attempts: 2 });
    const art = (id: string, kind: string, version: number, content: string, created_at: number): TaskArtifact => ({
      id, kind, version, content, created_at, task_id: t.id, stage: kind === "review" ? "review" : "implementing", thread_id: null,
    });
    setup([t], { [M.TASK_GET]: () => detail(t, [
      art("i1", "implementation", 1, "Primeira implementação", 1),
      art("r1", "review", 1, 'Inspecionado.\n<apex-result>{"verdict":"changes_requested","summary":"Falta validação","findings":["Tratar entrada vazia"]}</apex-result>', 2),
      art("i2", "implementation", 2, "Validação implementada", 3),
      art("r2", "review", 2, '<apex-result>{"verdict":"approved","summary":"Critérios atendidos","findings":[]}</apex-result>', 4),
    ]) });
    const user = userEvent.setup();
    await user.click(await screen.findByText("Ciclo de correção"));
    await user.click(screen.getByRole("tab", { name: "Resultados" }));
    expect(await screen.findByText("Primeira implementação")).toBeInTheDocument();
    expect(screen.getByText("Validação implementada")).toBeInTheDocument();
    expect(screen.getByText("Tratar entrada vazia")).toBeInTheDocument();
    expect(screen.getByText("Aprovado")).toBeInTheDocument();
    expect(screen.getByText("Alterações solicitadas")).toBeInTheDocument();
    expect(screen.getByText("Reviews realizados: 2")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Review v2" })).toBeInTheDocument();
    expect(screen.queryByText(/<apex-result>/)).toBeNull();
  });

  it("retoma implementação bloqueada e explica o reinício do limite de reviews", async () => {
    const t = task({ id: "t1", number: 1, title: "Bloqueada", stage: "review", status: "blocked", review_attempts: 3, error: "Limite de 3 reviews atingido" });
    const m = setup([t], {
      [M.TASK_GET]: () => detail(t),
      [M.TASK_RETRY]: () => ({ ...t, stage: "implementing", status: "queued", review_attempts: 0, error: null }),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Bloqueada" }));
    expect(await screen.findByText(/reinicia o contador de reviews/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retomar implementação" }));
    await waitFor(() => expect(m.calls.find((c) => c.method === M.TASK_RETRY)?.params).toEqual({ id: "t1" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Retomar implementação" })).toBeNull());
    expect(screen.getByRole("region", { name: "Raia Implementação" })).toHaveTextContent("Bloqueada");
  });
});

describe("TasksPage — acesso ao Pull Request", () => {
  it("indica publicação em andamento e exibe feedback de checks no histórico", async () => {
    const t = task({ id: "publishing", number: 1, title: "Publicando", stage: "pull_request", status: "running" });
    setup([t], { [M.TASK_GET]: () => detail(t, [{ id:"fb",task_id:t.id,stage:"pull_request",kind:"pr_feedback",version:1,content:"CI falhou: corrigir entrada",thread_id:null,created_at:1 }]) });
    const user=userEvent.setup();
    expect(await screen.findByText("Publicando PR…")).toBeInTheDocument();
    await user.click(screen.getByRole("button",{name:"Publicando"}));
    await user.click(screen.getByRole("tab",{name:"Resultados"}));
    expect(await screen.findByText("CI falhou: corrigir entrada")).toBeInTheDocument();
  });

  const prTask = task({ id: "pr-task", number: 5, title: "Task com PR", stage: "pull_request", status: "waiting_human", branch: "apex/task-5", pr_number: 42, pr_url: "https://github.com/acme/app/pull/42", pr_state: "OPEN" });
  const pr = {
    number: 42, title: "Implementar login", state: "OPEN", author: "dev", head_ref: "apex/task-5", base_ref: "main", url: prTask.pr_url,
    is_draft: false, body: "## Objetivo\nLogin seguro", mergeable: "MERGEABLE", review_decision: "REVIEW_REQUIRED",
    checks: [{ name: "CI", status: "COMPLETED", conclusion: "SUCCESS", url: "https://github.com/acme/app/actions/runs/1" }],
    diff: "diff --git a/login.ts b/login.ts\n+const login = true;",
  };

  it("abre o PR no navegador do sistema direto do card", async () => {
    const { openExternalUrl } = await import("../../lib/openExternalUrl");
    setup([prTask]);
    const card = (await screen.findByText("Task com PR")).closest("article")!;
    await userEvent.click(within(card).getByRole("button", { name: "Abrir PR no navegador" }));
    expect(openExternalUrl).toHaveBeenCalledWith("https://github.com/acme/app/pull/42");
    expect(screen.queryByRole("complementary", { name: "Detalhes da task 5" })).toBeNull();
  });

  it("mostra descrição, checks e diff do PR dentro do app e envia aprovação explícita", async () => {
    const m = setup([prTask], { "task.pr": () => pr, "task.pr_review": () => null });
    const user = userEvent.setup();
    const card = (await screen.findByText("Task com PR")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Ver PR no app" }));
    const modal = await screen.findByRole("dialog", { name: "Pull Request #42" });
    expect(await within(modal).findByText("Login seguro")).toBeInTheDocument();
    expect(within(modal).getByText("CI")).toBeInTheDocument();
    await user.click(within(modal).getByRole("tab", { name: "Alterações" }));
    expect(within(modal).getByText(/const login = true/)).toBeInTheDocument();
    expect(m.calls.some((c) => c.method === "task.pr_review")).toBe(false);
    await user.click(within(modal).getByRole("button", { name: "Aprovar PR" }));
    await screen.findByText("Aprovação enviada ao GitHub.");
    expect(m.calls.find((c) => c.method === "task.pr_review")?.params).toEqual({ id: "pr-task", event: "approve", body: "" });
  });

  it("informa que o PR ainda não foi publicado, sem fabricar um link", async () => {
    const unpublished = { ...prTask, pr_number: null, pr_url: null, pr_state: null, status: "queued" as const };
    setup([unpublished], { "task.pr": () => { throw new Error("PR ainda não publicado para esta branch."); } });
    const user = userEvent.setup();
    const card = (await screen.findByText("Task com PR")).closest("article")!;
    expect(within(card).getByText("Aguardando publicação do PR")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Ver PR no app" }));
    expect(await screen.findByText(/PR ainda não publicado para esta branch/)).toBeInTheDocument();
  });

  it("localiza o PR pela task antes de abrir o navegador quando ainda não há URL salva", async () => {
    const { openExternalUrl } = await import("../../lib/openExternalUrl");
    const t = { ...prTask, pr_number: null, pr_url: null };
    const m = setup([t], { "task.pr": () => pr });
    const card = (await screen.findByText("Task com PR")).closest("article")!;
    await userEvent.click(within(card).getByRole("button", { name: "Abrir PR no navegador" }));
    await waitFor(() => expect(m.calls.find((c) => c.method === "task.pr")?.params).toEqual({ id: "pr-task" }));
    expect(openExternalUrl).toHaveBeenCalledWith("https://github.com/acme/app/pull/42");
  });

  it("exige comentário para solicitar alterações e mostra recusa do GitHub sem anunciar sucesso", async () => {
    const m = setup([prTask], { "task.pr": () => pr, "task.pr_review": () => { throw new Error("GitHub recusou a revisão"); } });
    const user = userEvent.setup();
    const card = (await screen.findByText("Task com PR")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Ver PR no app" }));
    const modal = await screen.findByRole("dialog", { name: "Pull Request #42" });
    const button = within(modal).getByRole("button", { name: "Solicitar alterações no PR" });
    expect(button).toBeDisabled();
    await user.type(within(modal).getByLabelText("Comentário da revisão"), "Tratar entrada vazia");
    await user.click(button);
    expect(await within(modal).findByRole("alert")).toHaveTextContent("GitHub recusou a revisão");
    expect(m.calls.find((c) => c.method === "task.pr_review")?.params).toEqual({ id: "pr-task", event: "request_changes", body: "Tratar entrada vazia" });
    expect(within(modal).queryByText("Alterações solicitadas no GitHub.")).toBeNull();
  });
});
