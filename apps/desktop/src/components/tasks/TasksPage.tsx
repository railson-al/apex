import { useEffect, useMemo, useRef, useState, type DragEvent } from "react";
import "./tasks.css";
import { useApi } from "../../lib/api";
import { M, type Project, type Task, type TaskStage } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { usePipelineStatus, useTasks } from "../../lib/useTasks";
import {
  STATUS_LABEL,
  activeTaskCount,
  boardLanes,
  canDropOn,
  isHumanStage,
  priorityLabel,
  tasksInStage,
  type LaneDef,
} from "../../lib/tasks";
import { Icon } from "../common/Icon";
import { ProjectIcon } from "../sidebar/ProjectIcon";
import { LegacyImportBanner } from "./LegacyImportBanner";
import { NewTaskDialog } from "./NewTaskDialog";
import { TaskDetail } from "./TaskDetail";
import { TaskPrActions } from "./TaskPrActions";
import { ProjectPipelineDialog } from "./PipelineOverrides";
import { TaskCost, TaskPrBadge } from "./TaskMetrics";

const TOAST_MS = 6000;

/** Cor da raia (etiqueta e fundo), como as opções de status de um banco de dados. Sem entrada: cinza. */
const LANE_TONE: Partial<Record<TaskStage, string>> = {
  research: "purple", planning: "blue", awaiting_approval: "yellow", implementing: "orange",
  review: "pink", pull_request: "brown", done: "green", canceled: "red",
};

export function TasksPage() {
  const api = useApi();
  const projects = useAsync(() => api.call<Project[]>(M.PROJECT_LIST), [api]);
  const [projectFilter, setProjectFilter] = useState("");
  const [showCanceled, setShowCanceled] = useState(false);
  const board = useTasks(projectFilter || null);
  const pipeline = usePipelineStatus();
  const [creating, setCreating] = useState(false);
  const [projectConfig, setProjectConfig] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  // raia de origem do arraste em curso: decide quais raias aceitam o card
  const [dragFrom, setDragFrom] = useState<TaskStage | null>(null);
  const [overStage, setOverStage] = useState<TaskStage | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  // a ref guarda o id arrastado: o dataTransfer não fica disponível em todos os eventos
  const dragRef = useRef<string | null>(null);

  const projectById = useMemo(() => new Map((projects.data ?? []).map((p) => [p.id, p])), [projects.data]);
  const lanes = boardLanes(showCanceled);
  const selected = board.tasks.find((t) => t.id === selectedId) ?? null;
  const total = activeTaskCount(board.tasks);
  useEffect(() => api.onNotification((n) => {
    if (n.method === M.EV_PROJECT_UPDATED) void projects.reload();
  }), [api, projects.reload]);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), TOAST_MS);
    return () => clearTimeout(t);
  }, [toast]);

  function startDrag(id: string, e: DragEvent) {
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", id);
    dragRef.current = id;
    setDragId(id);
    setDragFrom(board.tasks.find((t) => t.id === id)?.stage ?? null);
  }

  function endDrag() {
    dragRef.current = null;
    setDragId(null);
    setDragFrom(null);
    setOverStage(null);
  }

  function over(stage: TaskStage, e: DragEvent) {
    if (!canDropOn(stage, dragFrom)) {
      e.dataTransfer.dropEffect = "none";
      if (overStage === stage) setOverStage(null);
      return;
    }
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (overStage !== stage) setOverStage(stage);
  }

  function drop(stage: TaskStage, beforeId: string | undefined, e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    const id = dragRef.current ?? e.dataTransfer.getData("text/plain");
    const from = board.tasks.find((t) => t.id === id)?.stage;
    endDrag();
    if (!id || id === beforeId) return;
    if (!canDropOn(stage, from)) {
      setToast("Esta etapa é controlada pela pipeline. Arraste para Backlog, To Do ou Done.");
      return;
    }
    board.move(id, stage, beforeId).catch((err) => setToast(`Não foi possível mover a task: ${String(err)}`));
  }

  const error = board.error ?? projects.error;

  return (
    <div className="kanban">
      <div className="kanban-page">
      <header className="kanban-header">
        <Icon name="tasks" size={30} className="kanban-header-icon" />
        <h1 className="kanban-title">Tarefas</h1>
      </header>
      <div className="kanban-viewbar">
        <span className="kanban-subtitle" aria-live="polite">
          {board.loading && board.tasks.length === 0 ? "Carregando…" : `${total} ${total === 1 ? "task" : "tasks"}`}
        </span>
        {pipeline && (
          <span className="kanban-pipeline" aria-live="polite" title="Execuções da pipeline">
            {`Executando ${pipeline.running}/${pipeline.max_concurrent} · Na fila ${pipeline.queued}`}
          </span>
        )}
        <div className="kanban-toolbar">
          <label className="kanban-filter">
            <span className="visually-hidden">Filtrar por projeto</span>
            <select aria-label="Filtrar por projeto" value={projectFilter} onChange={(e) => setProjectFilter(e.target.value)}>
              <option value="">Todos os projetos</option>
              {projects.data?.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
          <label className="kanban-toggle">
            <input type="checkbox" checked={showCanceled} onChange={(e) => setShowCanceled(e.target.checked)} />
            Mostrar canceladas
          </label>
          <button type="button" className="ghost" disabled={!projectFilter} title={projectFilter ? "Configurar agentes do projeto" : "Selecione um projeto no filtro"} onClick={() => setProjectConfig(true)}>Agentes do projeto</button>
          <button type="button" className="kanban-new-btn" onClick={() => setCreating(true)} disabled={!projects.data?.length}>
            <Icon name="plus" size={14} /> Nova task
          </button>
        </div>
      </div>

      <LegacyImportBanner projects={projects.data ?? []} create={board.create} />
      {error && <div className="error">{error}</div>}

        <div className="kanban-board">
          {lanes.map((lane) => (
            <KanbanLane
              key={lane.id}
              lane={lane}
              tasks={tasksInStage(board.tasks, lane.id)}
              projectById={projectById}
              dragId={dragId}
              locked={dragFrom !== null && !canDropOn(lane.id, dragFrom)}
              isOver={overStage === lane.id}
              onOver={over}
              onLeave={() => setOverStage(null)}
              onDrop={drop}
              onDragStart={startDrag}
              onDragEnd={endDrag}
              onOpen={setSelectedId}
              selectedId={selectedId}
            />
          ))}
        </div>
      </div>

        {selected && (
          <TaskDetail
            key={selected.id}
            task={selected}
            project={projectById.get(selected.project_id) ?? null}
            actions={board}
            onClose={() => setSelectedId(null)}
          />
        )}

      {toast && (
        <div className="kanban-toast" role="alert">
          <span>{toast}</span>
          <button type="button" className="ghost icon-btn" aria-label="Fechar aviso" onClick={() => setToast(null)}>
            <Icon name="close" size={12} />
          </button>
        </div>
      )}

      {creating && (
        <NewTaskDialog
          projects={projects.data ?? []}
          initialProjectId={projectFilter || null}
          create={board.create}
          attach={board.attach}
          move={board.move}
          onClose={() => setCreating(false)}
        />
      )}
      {projectConfig && projectById.get(projectFilter) && <ProjectPipelineDialog project={projectById.get(projectFilter)!} onClose={() => setProjectConfig(false)} onSaved={() => void projects.reload()} />}
    </div>
  );
}

function KanbanLane({
  lane, tasks, projectById, dragId, locked, isOver, selectedId,
  onOver, onLeave, onDrop, onDragStart, onDragEnd, onOpen,
}: {
  lane: LaneDef;
  tasks: Task[];
  projectById: Map<string, Project>;
  dragId: string | null;
  /** Durante um arraste, a raia não aceita o card (controlada pela pipeline). */
  locked: boolean;
  isOver: boolean;
  selectedId: string | null;
  onOver: (stage: TaskStage, e: DragEvent) => void;
  onLeave: () => void;
  onDrop: (stage: TaskStage, beforeId: string | undefined, e: DragEvent) => void;
  onDragStart: (id: string, e: DragEvent) => void;
  onDragEnd: () => void;
  onOpen: (id: string) => void;
}) {
  const human = isHumanStage(lane.id);
  const classes = [
    "kanban-lane",
    isOver && "is-over",
    locked && "is-locked",
    LANE_TONE[lane.id] && `tone-${LANE_TONE[lane.id]}`,
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <section
      aria-label={`Raia ${lane.title}`}
      className={classes}
      onDragOver={(e) => onOver(lane.id, e)}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) onLeave();
      }}
      onDrop={(e) => onDrop(lane.id, undefined, e)}
    >
      <header className="kanban-lane-head">
        <h2 className="kanban-lane-title">
          <span className="kanban-lane-dot" aria-hidden="true" />
          {lane.title}
        </h2>
        <span className="kanban-count" aria-label={`${tasks.length} tasks`}>{tasks.length}</span>
        {human && <span className="kanban-human" title="A pipeline para aqui e espera por você">Sua vez</span>}
      </header>

      <div className="kanban-cards">
        {tasks.length === 0 && <p className="kanban-empty">Nenhuma task</p>}
        {tasks.map((task) => {
          const project = projectById.get(task.project_id) ?? null;
          const attachments = task.attachments.length;
          return (
            <article
              key={task.id}
              className={[
                "kanban-card",
                `is-${task.status}`,
                dragId === task.id && "is-dragging",
                selectedId === task.id && "is-selected",
                task.status === "waiting_human" && "needs-human",
              ].filter(Boolean).join(" ")}
              draggable
              onDragStart={(e) => onDragStart(task.id, e)}
              onDragEnd={onDragEnd}
              onDragOver={(e) => onOver(lane.id, e)}
              onDrop={(e) => onDrop(lane.id, task.id, e)}
              onClick={() => onOpen(task.id)}
            >
              <h3 className="kanban-card-title">
                <button type="button" className="kanban-card-open">{task.title}</button>
              </h3>
              <div className="kanban-card-top">
                <span className="kanban-card-number">#{task.number}</span>
                <span className="kanban-card-project" title={project?.name ?? "Projeto removido"}>
                  {project && <ProjectIcon project={project} size={12} />}
                  <span className="kanban-card-project-name">{project?.name ?? "Projeto removido"}</span>
                </span>
                <span className={`kanban-prio kanban-prio-${task.priority}`}>{priorityLabel(task.priority)}</span>
              </div>
              <div className="kanban-card-foot">
                <span className="kanban-card-branch" title={`Branch base: ${task.base_branch}`}>
                  <Icon name="git-branch" size={12} />
                  <span>{task.base_branch}</span>
                </span>
                {attachments > 0 && (
                  <span className="kanban-card-attach" title={`${attachments} anexo(s)`} aria-label={`${attachments} anexo(s)`}>
                    <Icon name="paperclip" size={12} />
                    {attachments}
                  </span>
                )}
                <CardStatus task={task} />
              </div>
              {(task.stage === "pull_request" || task.pr_url) && <TaskPrActions task={task} />}
              <TaskPrBadge task={task} />
              <TaskCost usage={task.usage} />
            </article>
          );
        })}
      </div>
    </section>
  );
}

/** Estado da execução no card: "Na fila", "Executando" (pulso), "Aguardando você", "Erro", "Bloqueada". */
function CardStatus({ task }: { task: Task }) {
  if (task.status === "idle") return null;
  return (
    <span className={`kanban-card-status is-${task.status}`}>
      {task.status === "running" && <span className="kanban-spinner" aria-hidden="true" />}
      {task.status === "error" && <Icon name="alert" size={12} />}
      {STATUS_LABEL[task.status]}
    </span>
  );
}
