import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CANCELED_LANE,
  LANES,
  LEGACY_STORAGE_KEY,
  activeTaskCount,
  applyTaskDeleted,
  applyTaskNotification,
  applyTaskUpdated,
  baseName,
  boardLanes,
  formatBytes,
  isHumanStage,
  laneTitle,
  legacyStage,
  loadLegacyTasks,
  optimisticMove,
  priorityLabel,
  sortTasks,
  tasksInStage,
} from "../tasks";
import { M, type DaemonNotification, type Task, type TaskStage } from "../protocol";

const base = (id: string, stage: TaskStage = "backlog", queue_pos = 0, extra: Partial<Task> = {}): Task => ({
  id,
  number: Number(id.replace(/\D/g, "")) || 1,
  project_id: "p1",
  title: id,
  description: "",
  base_branch: "main",
  priority: "medium",
  stage,
  status: "idle",
  queue_pos,
  branch: null,
  worktree_path: null,
  agent_config: null,
  review_attempts: 0,
  pr_number: null,
  pr_url: null,
  pr_state: null,
  error: null,
  created_at: 1,
  updated_at: 1,
  attachments: [],
  ...extra,
});

describe("LANES", () => {
  it("tem as 9 raias na ordem e títulos pt-BR, sem canceled", () => {
    expect(LANES.map((l) => [l.id, l.title])).toEqual([
      ["backlog", "Backlog"],
      ["todo", "To Do"],
      ["research", "Pesquisa"],
      ["planning", "Planejamento"],
      ["awaiting_approval", "Aprovação"],
      ["implementing", "Implementação"],
      ["review", "Review"],
      ["pull_request", "Pull Request"],
      ["done", "Done"],
    ]);
    expect(LANES.map((l) => l.id)).not.toContain("canceled");
  });

  it("marca como humanas só awaiting_approval e pull_request", () => {
    expect(LANES.filter((l) => l.human).map((l) => l.id)).toEqual(["awaiting_approval", "pull_request"]);
    expect(isHumanStage("awaiting_approval")).toBe(true);
    expect(isHumanStage("implementing")).toBe(false);
  });

  it("canceladas são uma 10ª coluna só quando pedida", () => {
    expect(boardLanes(false)).toHaveLength(9);
    expect(boardLanes(true)).toHaveLength(10);
    expect(boardLanes(true)[9]).toBe(CANCELED_LANE);
    expect(laneTitle("canceled")).toBe("Canceladas");
  });
});

describe("ordenação e agrupamento", () => {
  it("sortTasks ordena por queue_pos e desempata por created_at sem mutar", () => {
    const a = base("a", "todo", 2, { created_at: 1 });
    const b = base("b", "todo", 1, { created_at: 9 });
    const c = base("c", "todo", 1, { created_at: 3 });
    const input = [a, b, c];
    expect(sortTasks(input).map((t) => t.id)).toEqual(["c", "b", "a"]);
    expect(input.map((t) => t.id)).toEqual(["a", "b", "c"]);
  });

  it("tasksInStage filtra a raia e ordena", () => {
    const tasks = [base("a", "done", 1), base("b", "todo", 2), base("c", "todo", 0)];
    expect(tasksInStage(tasks, "todo").map((t) => t.id)).toEqual(["c", "b"]);
    expect(tasksInStage(tasks, "research")).toEqual([]);
  });

  it("activeTaskCount ignora canceladas", () => {
    expect(activeTaskCount([base("a"), base("b", "canceled")])).toBe(1);
  });
});

describe("applyTaskUpdated / applyTaskDeleted", () => {
  it("substitui por id mantendo a posição", () => {
    const tasks = [base("a"), base("b")];
    const next = applyTaskUpdated(tasks, base("a", "review"));
    expect(next.map((t) => [t.id, t.stage])).toEqual([["a", "review"], ["b", "backlog"]]);
  });

  it("insere no fim quando a task é nova", () => {
    expect(applyTaskUpdated([base("a")], base("z")).map((t) => t.id)).toEqual(["a", "z"]);
  });

  it("remove por id sem mutar", () => {
    const tasks = [base("a"), base("b")];
    expect(applyTaskDeleted(tasks, "a").map((t) => t.id)).toEqual(["b"]);
    expect(tasks).toHaveLength(2);
  });
});

describe("applyTaskNotification", () => {
  it("task.updated move a task de raia", () => {
    const tasks = [base("a", "backlog")];
    const n: DaemonNotification = { method: M.EV_TASK_UPDATED, params: { task: base("a", "done") } };
    expect(applyTaskNotification(tasks, n)[0].stage).toBe("done");
  });

  it("task.deleted remove a task", () => {
    const n: DaemonNotification = { method: M.EV_TASK_DELETED, params: { id: "a" } };
    expect(applyTaskNotification([base("a"), base("b")], n).map((t) => t.id)).toEqual(["b"]);
  });

  it("com projectId ignora tasks de outro projeto", () => {
    const tasks = [base("a")];
    const other = base("x", "todo", 0, { project_id: "p2" });
    const n: DaemonNotification = { method: M.EV_TASK_UPDATED, params: { task: other } };
    expect(applyTaskNotification(tasks, n, "p1")).toBe(tasks);
    expect(applyTaskNotification(tasks, n, "p2").map((t) => t.id)).toEqual(["a", "x"]);
  });

  it("ignora outros métodos e payloads malformados", () => {
    const tasks = [base("a")];
    expect(applyTaskNotification(tasks, { method: "thread.event", params: {} })).toBe(tasks);
    expect(applyTaskNotification(tasks, { method: M.EV_TASK_UPDATED, params: null })).toBe(tasks);
    expect(applyTaskNotification(tasks, { method: M.EV_TASK_DELETED, params: { id: 7 } })).toBe(tasks);
  });
});

describe("optimisticMove", () => {
  it("troca a raia e insere antes de beforeId na raia de destino", () => {
    const tasks = [base("a", "todo", 0), base("b", "todo", 1), base("c", "done", 0)];
    const next = optimisticMove(tasks, "c", "todo", "a");
    expect(tasksInStage(next, "todo").map((t) => t.id)).toEqual(["c", "a", "b"]);
    expect(next.find((t) => t.id === "c")?.stage).toBe("todo");
  });

  it("sem beforeId vai para o fim da raia", () => {
    const tasks = [base("a", "todo", 0), base("b", "done", 0)];
    expect(tasksInStage(optimisticMove(tasks, "b", "todo"), "todo").map((t) => t.id)).toEqual(["a", "b"]);
  });

  it("reordena dentro da mesma raia", () => {
    const tasks = [base("a", "todo", 0), base("b", "todo", 1), base("c", "todo", 2)];
    expect(tasksInStage(optimisticMove(tasks, "a", "todo", "c"), "todo").map((t) => t.id)).toEqual(["b", "a", "c"]);
  });

  it("beforeId inexistente cai no fim; id desconhecido retorna o mesmo array", () => {
    const tasks = [base("a", "todo", 0)];
    expect(tasksInStage(optimisticMove(tasks, "b", "todo", "zzz"), "todo").map((t) => t.id)).toEqual(["a"]);
    expect(optimisticMove(tasks, "nope", "done")).toBe(tasks);
  });
});

describe("formatação", () => {
  it("priorityLabel em pt-BR", () => {
    expect(priorityLabel("low")).toBe("Baixa");
    expect(priorityLabel("medium")).toBe("Média");
    expect(priorityLabel("high")).toBe("Alta");
    expect(priorityLabel("urgent")).toBe("Urgente");
  });

  it("formatBytes", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2,0 KB");
    expect(formatBytes(3 * 1024 * 1024)).toBe("3,0 MB");
  });

  it("baseName aceita barras de Windows e Unix", () => {
    expect(baseName("/tmp/a/arquivo.png")).toBe("arquivo.png");
    expect(baseName("C:\\docs\\nota.pdf")).toBe("nota.pdf");
  });
});

describe("loadLegacyTasks / legacyStage", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it("retorna [] quando não há nada salvo", () => {
    expect(loadLegacyTasks()).toEqual([]);
  });

  it("retorna [] para JSON inválido ou que não é array", () => {
    localStorage.setItem(LEGACY_STORAGE_KEY, "{não é json");
    expect(loadLegacyTasks()).toEqual([]);
    localStorage.setItem(LEGACY_STORAGE_KEY, JSON.stringify({ id: "a" }));
    expect(loadLegacyTasks()).toEqual([]);
  });

  it("descarta entradas inválidas e mantém as válidas", () => {
    const valid = { id: "ok", title: "Ok", lane: "in_progress", createdAt: 5, description: "d" };
    localStorage.setItem(
      LEGACY_STORAGE_KEY,
      JSON.stringify([
        valid,
        null,
        "texto",
        { id: 1, title: "x", lane: "done", createdAt: 1 },
        { id: "b", title: "x", lane: "inexistente", createdAt: 1 },
        { id: "c", title: "x", lane: "todo" },
        { id: "d", title: "x", lane: "todo", createdAt: 1, description: 10 },
      ]),
    );
    expect(loadLegacyTasks()).toEqual([valid]);
  });

  it("não lança quando o localStorage falha ao ler", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    expect(loadLegacyTasks()).toEqual([]);
  });

  it("To Do continua em To Do; as demais raias antigas vão para Backlog", () => {
    expect(legacyStage("todo")).toBe("todo");
    expect(legacyStage("backlog")).toBe("backlog");
    expect(legacyStage("in_progress")).toBe("backlog");
    expect(legacyStage("review")).toBe("backlog");
    expect(legacyStage("done")).toBe("backlog");
  });
});
