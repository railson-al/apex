import { useCallback, useEffect, useRef, useState } from "react";
import { useApi } from "./api";
import {
  M,
  type PipelineStatus,
  type Task,
  type TaskAttachment,
  type TaskCreateParams,
  type TaskDetailResult,
  type TaskMoveParams,
  type TaskStage,
  type TaskUpdateParams,
} from "./protocol";
import { applyTaskDeleted, applyTaskNotification, applyTaskUpdated, optimisticMove } from "./tasks";

export type TaskPatch = Omit<TaskUpdateParams, "id">;

export interface TasksState {
  tasks: Task[];
  loading: boolean;
  error: string | null;
  reload: () => Promise<void>;
  create: (params: TaskCreateParams) => Promise<Task>;
  /** Otimista: a task muda de raia antes da resposta; reverte se o daemon recusar. */
  move: (id: string, stage: TaskStage, beforeId?: string) => Promise<void>;
  update: (id: string, patch: TaskPatch) => Promise<Task>;
  remove: (id: string) => Promise<void>;
  /** Copia um arquivo para a task (`task.attach`). Recarrega a task para refletir os anexos. */
  attach: (taskId: string, sourcePath: string) => Promise<TaskAttachment>;
  /** Remove um anexo (`task.detach` recebe o id do anexo). */
  detach: (taskId: string, attachmentId: string) => Promise<void>;
  /** Aprova o plano (exige `awaiting_approval`). */
  approve: (id: string) => Promise<Task>;
  /** Pede novo plano com o feedback (exige `awaiting_approval` e texto não vazio). */
  requestChanges: (id: string, feedback: string) => Promise<Task>;
  /** Cancela a etapa em curso; a worktree é preservada. */
  cancel: (id: string) => Promise<Task>;
  /** Tenta de novo uma task em `error` ou `blocked`. */
  retry: (id: string) => Promise<Task>;
}

/**
 * Lista de tasks (de um projeto ou de todos), mantida em sincronia com
 * `task.updated` / `task.deleted` e com as ações de escrita.
 */
export function useTasks(projectId?: string | null): TasksState {
  const api = useApi();
  const pid = projectId || null;
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);
  // snapshot do render atual: usado pelo move para reverter só a task afetada
  const tasksRef = useRef<Task[]>(tasks);
  tasksRef.current = tasks;
  const projectRef = useRef(pid);
  projectRef.current = pid;
  const storeTask = useCallback((task: Task) => setTasks((prev) => {
    return projectRef.current && task.project_id !== projectRef.current
      ? applyTaskDeleted(prev, task.id) : applyTaskUpdated(prev, task);
  }), []);

  const load = useCallback(async () => {
    const my = ++seq.current;
    setLoading(true);
    try {
      const list = await api.call<Task[]>(M.TASK_LIST, pid ? { project_id: pid } : {});
      if (my === seq.current) {
        setTasks(list);
        setError(null);
      }
    } catch (e) {
      if (my === seq.current) setError(String(e));
    } finally {
      if (my === seq.current) setLoading(false);
    }
  }, [api, pid]);

  useEffect(() => {
    setTasks([]);
    void load();
    return () => {
      seq.current++; // descarta respostas em voo
    };
  }, [load]);

  useEffect(
    () => api.onNotification((n) => setTasks((prev) => applyTaskNotification(prev, n, pid))),
    [api, pid],
  );

  // ao reconectar com o daemon, recarrega: notificações da queda foram perdidas
  useEffect(() => {
    let wasDown = false;
    return api.onConnection((s) => {
      if (!s.connected) wasDown = true;
      else if (wasDown) {
        wasDown = false;
        void load();
      }
    });
  }, [api, load]);

  const create = useCallback(
    async (params: TaskCreateParams) => {
      const task = await api.call<Task>(M.TASK_CREATE, params);
      storeTask(task);
      return task;
    },
    [api, storeTask],
  );

  const move = useCallback(
    async (id: string, stage: TaskStage, beforeId?: string) => {
      const snapshot = tasksRef.current;
      const before = snapshot.find((t) => t.id === id);
      setTasks((prev) => optimisticMove(prev, id, stage, beforeId));
      try {
        const params: TaskMoveParams = beforeId ? { id, stage, before_id: beforeId } : { id, stage };
        const task = await api.call<Task>(M.TASK_MOVE, params);
        storeTask(task);
      } catch (e) {
        if (before) setTasks((prev) => prev.map((task) => {
          const original = snapshot.find((t) => t.id === task.id);
          if (!original || original.updated_at !== task.updated_at) return task;
          if (original.stage !== before.stage && original.stage !== stage) return task;
          if (task.id === id && task.stage === stage) return { ...task, stage: original.stage, queue_pos: original.queue_pos };
          if (task.id !== id && task.stage === original.stage) return { ...task, queue_pos: original.queue_pos };
          return task;
        }));
        throw e;
      }
    },
    [api, storeTask],
  );

  const update = useCallback(
    async (id: string, patch: TaskPatch) => {
      const task = await api.call<Task>(M.TASK_UPDATE, { id, ...patch });
      storeTask(task);
      return task;
    },
    [api, storeTask],
  );

  const remove = useCallback(
    async (id: string) => {
      await api.call(M.TASK_DELETE, { id });
      setTasks((prev) => applyTaskDeleted(prev, id));
    },
    [api],
  );

  const refresh = useCallback(
    async (taskId: string) => {
      const { task } = await api.call<TaskDetailResult>(M.TASK_GET, { id: taskId });
      storeTask(task);
    },
    [api, storeTask],
  );

  const attach = useCallback(
    async (taskId: string, sourcePath: string) => {
      const att = await api.call<TaskAttachment>(M.TASK_ATTACH, { task_id: taskId, source_path: sourcePath });
      await refresh(taskId);
      return att;
    },
    [api, refresh],
  );

  const detach = useCallback(
    async (taskId: string, attachmentId: string) => {
      await api.call(M.TASK_DETACH, { id: attachmentId });
      await refresh(taskId);
    },
    [api, refresh],
  );

  /** Ações de pipeline: o daemon devolve a task atualizada; ela entra na lista na hora. */
  const transition = useCallback(
    async (method: string, params: Record<string, unknown>) => {
      const task = await api.call<Task>(method, params);
      storeTask(task);
      return task;
    },
    [api, storeTask],
  );
  const approve = useCallback((id: string) => transition(M.TASK_APPROVE, { id }), [transition]);
  const requestChanges = useCallback(
    (id: string, feedback: string) => transition(M.TASK_REQUEST_CHANGES, { id, feedback }),
    [transition],
  );
  const cancel = useCallback((id: string) => transition(M.TASK_CANCEL, { id }), [transition]);
  const retry = useCallback((id: string) => transition(M.TASK_RETRY, { id }), [transition]);

  return {
    tasks, loading, error, reload: load, create, move, update, remove, attach, detach,
    approve, requestChanges, cancel, retry,
  };
}

/**
 * Status global da pipeline (`pipeline.status`), atualizado pelo evento
 * `pipeline.status`. `null` enquanto não chegou (ou se o daemon não responder).
 */
export function usePipelineStatus(): PipelineStatus | null {
  const api = useApi();
  const [status, setStatus] = useState<PipelineStatus | null>(null);
  useEffect(() => {
    let alive = true;
    const fetchStatus = () =>
      api.call<PipelineStatus>(M.PIPELINE_STATUS).then(
        (s) => { if (alive) setStatus(s); },
        () => { /* sem indicador: a página segue funcionando */ },
      );
    void fetchStatus();
    const offNote = api.onNotification((n) => {
      if (n.method === M.EV_PIPELINE_STATUS && alive) setStatus(n.params as PipelineStatus);
    });
    // após reconectar, as notificações da queda se perderam: busca de novo
    let wasDown = false;
    const offConn = api.onConnection((s) => {
      if (!s.connected) wasDown = true;
      else if (wasDown) {
        wasDown = false;
        void fetchStatus();
      }
    });
    return () => {
      alive = false;
      offNote();
      offConn();
    };
  }, [api]);
  return status;
}
