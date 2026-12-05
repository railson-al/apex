import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  STORAGE_KEY,
  addTask,
  loadTasks,
  moveTask,
  removeTask,
  saveTasks,
  updateTask,
  type Task,
} from "../tasks";

const base = (id: string, lane: Task["lane"] = "backlog"): Task => ({ id, title: id, lane, createdAt: 1 });

describe("addTask", () => {
  it("faz trim do título e adiciona no fim", () => {
    const tasks = [base("a")];
    const next = addTask(tasks, { title: "  Nova tarefa  ", lane: "todo" });
    expect(next).toHaveLength(2);
    expect(next[1].title).toBe("Nova tarefa");
    expect(next[1].lane).toBe("todo");
    expect(next[1].id).toEqual(expect.any(String));
    expect(next[1].id).not.toBe("a");
    expect(next[1].description).toBeUndefined();
  });

  it("faz trim da descrição e omite descrição vazia", () => {
    const withDesc = addTask([], { title: "x", description: "  detalhe  ", lane: "backlog" });
    expect(withDesc[0].description).toBe("detalhe");
    const noDesc = addTask([], { title: "x", description: "   ", lane: "backlog" });
    expect(noDesc[0]).not.toHaveProperty("description");
  });

  it("ignora título vazio ou só com espaços", () => {
    const tasks = [base("a")];
    expect(addTask(tasks, { title: "", lane: "backlog" })).toEqual(tasks);
    expect(addTask(tasks, { title: "   \n\t ", lane: "backlog" })).toEqual(tasks);
  });

  it("não muta o array original", () => {
    const tasks = [base("a")];
    addTask(tasks, { title: "b", lane: "backlog" });
    expect(tasks).toHaveLength(1);
  });
});

describe("moveTask", () => {
  it("troca a raia e mantém o card", () => {
    const tasks = [base("a"), base("b", "todo")];
    const next = moveTask(tasks, "a", "done");
    expect(next.find((t) => t.id === "a")?.lane).toBe("done");
    expect(next.map((t) => t.id)).toEqual(["b", "a"]);
  });

  it("insere antes do beforeId na ordem do array", () => {
    const tasks = [base("a", "todo"), base("b", "todo"), base("c", "done")];
    const next = moveTask(tasks, "c", "todo", "a");
    expect(next.map((t) => t.id)).toEqual(["c", "a", "b"]);
    expect(next[0].lane).toBe("todo");
  });

  it("reordena dentro da mesma raia com beforeId", () => {
    const tasks = [base("a", "todo"), base("b", "todo"), base("c", "todo")];
    const next = moveTask(tasks, "a", "todo", "c");
    expect(next.map((t) => t.id)).toEqual(["b", "a", "c"]);
  });

  it("sem beforeId ou com beforeId inexistente vai para o fim", () => {
    const tasks = [base("a", "todo"), base("b", "done")];
    expect(moveTask(tasks, "a", "review").map((t) => t.id)).toEqual(["b", "a"]);
    expect(moveTask(tasks, "a", "review", "zzz").map((t) => t.id)).toEqual(["b", "a"]);
  });

  it("beforeId igual ao próprio id só troca a raia no lugar", () => {
    const tasks = [base("a", "todo"), base("b", "todo")];
    const next = moveTask(tasks, "a", "done", "a");
    expect(next.map((t) => t.id)).toEqual(["a", "b"]);
    expect(next[0].lane).toBe("done");
  });

  it("id inexistente retorna o mesmo array", () => {
    const tasks = [base("a")];
    expect(moveTask(tasks, "nope", "done")).toBe(tasks);
  });

  it("não muta o array original", () => {
    const tasks = [base("a"), base("b")];
    moveTask(tasks, "a", "done", "b");
    expect(tasks[0].lane).toBe("backlog");
    expect(tasks.map((t) => t.id)).toEqual(["a", "b"]);
  });
});

describe("updateTask", () => {
  it("atualiza título com trim e ignora título vazio", () => {
    const tasks = [base("a")];
    expect(updateTask(tasks, "a", { title: "  novo  " })[0].title).toBe("novo");
    expect(updateTask(tasks, "a", { title: "   " })[0].title).toBe("a");
  });

  it("atualiza descrição e remove quando vazia", () => {
    const withDesc = updateTask([base("a")], "a", { description: " texto " });
    expect(withDesc[0].description).toBe("texto");
    const cleared = updateTask(withDesc, "a", { description: "  " });
    expect(cleared[0]).not.toHaveProperty("description");
  });

  it("atualiza a raia e preserva id e createdAt", () => {
    const tasks = [{ ...base("a"), createdAt: 42 }];
    const next = updateTask(tasks, "a", { lane: "review" });
    expect(next[0]).toMatchObject({ id: "a", lane: "review", createdAt: 42 });
  });

  it("não muta e ignora ids inexistentes", () => {
    const tasks = [base("a")];
    const next = updateTask(tasks, "a", { title: "x" });
    expect(tasks[0].title).toBe("a");
    expect(next).not.toBe(tasks);
    expect(updateTask(tasks, "zzz", { title: "x" })).toEqual(tasks);
  });
});

describe("removeTask", () => {
  it("remove o card pelo id sem mutar o original", () => {
    const tasks = [base("a"), base("b")];
    expect(removeTask(tasks, "a").map((t) => t.id)).toEqual(["b"]);
    expect(tasks).toHaveLength(2);
  });
});

describe("loadTasks / saveTasks", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it("retorna [] quando não há nada salvo", () => {
    expect(loadTasks()).toEqual([]);
  });

  it("retorna [] para JSON inválido", () => {
    localStorage.setItem(STORAGE_KEY, "{não é json");
    expect(loadTasks()).toEqual([]);
  });

  it("retorna [] quando o JSON não é um array", () => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ id: "a" }));
    expect(loadTasks()).toEqual([]);
  });

  it("descarta entradas inválidas e mantém as válidas", () => {
    const valid = { id: "ok", title: "Ok", lane: "done", createdAt: 5, description: "d" };
    localStorage.setItem(
      STORAGE_KEY,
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
    expect(loadTasks()).toEqual([valid]);
  });

  it("salva e recarrega o mesmo conteúdo", () => {
    const tasks = [addTask([], { title: "Persistir", description: "x", lane: "review" })[0]];
    saveTasks(tasks);
    expect(JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null")).toEqual(tasks);
    expect(loadTasks()).toEqual(tasks);
  });

  it("não lança quando o localStorage falha ao salvar", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    expect(() => saveTasks([base("a")])).not.toThrow();
  });

  it("não lança quando o localStorage falha ao ler", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    expect(loadTasks()).toEqual([]);
  });
});
