import { useEffect, useRef, useState, type DragEvent } from "react";
import "./tasks.css";
import { Icon } from "../common/Icon";
import {
  LANES,
  addTask,
  loadTasks,
  moveTask,
  removeTask,
  restoreTask,
  saveTasks,
  tasksInLane,
  updateTask,
  type Lane,
  type Task,
} from "../../lib/tasks";

export function TasksPage() {
  const [tasks, setTasks] = useState<Task[]>(loadTasks);
  const [addingLane, setAddingLane] = useState<Lane | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  const [overLane, setOverLane] = useState<Lane | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [removed, setRemoved] = useState<{ task: Task; index: number } | null>(null);

  useEffect(() => {
    saveTasks(tasks);
  }, [tasks]);

  const handleDrop = (lane: Lane, beforeId: string | undefined, e: DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const id = dragId ?? e.dataTransfer.getData("text/plain");
    setDragId(null);
    setOverLane(null);
    if (!id) return;
    setTasks((prev) => moveTask(prev, id, lane, beforeId));
  };

  /** Fecha o formulário e, após renderizar, devolve o foco ao botão que o abriu. */
  const refocus = useRef<string | null>(null);
  useEffect(() => {
    if (!refocus.current) return;
    document.getElementById(refocus.current)?.focus();
    refocus.current = null;
  });
  const closeEdit = (id: string) => { refocus.current = `edit-${id}`; setEditingId(null); };
  const closeAdd = (lane: Lane) => { refocus.current = `add-${lane}`; setAddingLane(null); };

  const saveEdit = (task: Task, v: CardValues) => {
    setTasks((prev) => {
      const next = updateTask(prev, task.id, { title: v.title, description: v.description });
      return v.lane === task.lane ? next : moveTask(next, task.id, v.lane);
    });
    closeEdit(task.id);
  };

  const remove = (task: Task) => {
    setRemoved({ task, index: tasks.indexOf(task) });
    setTasks((prev) => removeTask(prev, task.id));
    refocus.current = "undo-remove";
  };

  const undoRemove = () => {
    if (!removed) return;
    setTasks((prev) => restoreTask(prev, removed.task, removed.index));
    refocus.current = `edit-${removed.task.id}`;
    setRemoved(null);
  };

  const total = tasks.length;

  return (
    <div className="kanban">
      <header className="kanban-header">
        <Icon name="tasks" size={20} className="kanban-header-icon" />
        <h1 className="kanban-title">Tarefas</h1>
        <span className="kanban-subtitle">
          {total} {total === 1 ? "tarefa" : "tarefas"}
        </span>
      </header>

      <div className="kanban-board">
        {LANES.map((lane) => {
          const laneTasks = tasksInLane(tasks, lane.id);
          const isOver = overLane === lane.id;
          return (
            <section
              key={lane.id}
              role="region"
              aria-label={`Raia ${lane.title}`}
              className={`kanban-lane${isOver ? " is-over" : ""}`}
              onDragOver={(e) => {
                e.preventDefault();
                e.dataTransfer.dropEffect = "move";
                if (overLane !== lane.id) setOverLane(lane.id);
              }}
              onDragLeave={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOverLane(null);
              }}
              onDrop={(e) => handleDrop(lane.id, undefined, e)}
            >
              <header className="kanban-lane-head">
                <h2 className="kanban-lane-title">{lane.title}</h2>
                <span className="kanban-count" aria-label={`${laneTasks.length} ${laneTasks.length === 1 ? "tarefa" : "tarefas"}`}>
                  {laneTasks.length}
                </span>
              </header>

              <div className="kanban-cards">
                {laneTasks.length === 0 && <p className="kanban-empty">Nenhuma tarefa</p>}
                {laneTasks.map((task) => (
                  <article
                    key={task.id}
                    className={`kanban-card${dragId === task.id ? " is-dragging" : ""}`}
                    draggable={editingId !== task.id}
                    onDragStart={(e) => {
                      e.dataTransfer.effectAllowed = "move";
                      e.dataTransfer.setData("text/plain", task.id);
                      setDragId(task.id);
                    }}
                    onDragEnd={() => {
                      setDragId(null);
                      setOverLane(null);
                    }}
                    onDragOver={(e) => {
                      e.preventDefault();
                      e.dataTransfer.dropEffect = "move";
                    }}
                    onDrop={(e) => handleDrop(lane.id, task.id, e)}
                  >
                    {editingId === task.id ? (
                      <CardForm
                        initial={task}
                        onCancel={() => closeEdit(task.id)}
                        onSubmit={(v) => saveEdit(task, v)}
                      />
                    ) : (
                      <>
                        <h3 className="kanban-card-title">{task.title}</h3>
                        {task.description && <p className="kanban-card-desc">{task.description}</p>}
                        <div className="kanban-card-actions">
                          <button
                            type="button" id={`edit-${task.id}`} title="Editar ou mover"
                            aria-label={`Editar ou mover ${task.title}`} onClick={() => setEditingId(task.id)}
                          >
                            <Icon name="pencil" size={14} />
                          </button>
                          <button
                            type="button" className="kanban-card-delete" title="Excluir"
                            aria-label={`Excluir ${task.title}`} onClick={() => remove(task)}
                          >
                            <Icon name="trash" size={14} />
                          </button>
                        </div>
                      </>
                    )}
                  </article>
                ))}
              </div>

              <div className="kanban-lane-foot">
                {addingLane === lane.id ? (
                  <CardForm
                    initial={{ lane: lane.id }}
                    onCancel={() => closeAdd(lane.id)}
                    onSubmit={(v) => {
                      setTasks((prev) => addTask(prev, v));
                      closeAdd(lane.id);
                    }}
                  />
                ) : (
                  <button type="button" id={`add-${lane.id}`} className="kanban-add" onClick={() => setAddingLane(lane.id)}>
                    <Icon name="plus" size={14} />
                    <span>Adicionar tarefa</span>
                  </button>
                )}
              </div>
            </section>
          );
        })}
      </div>
      <div className="kanban-undo-slot" role="status">
        {removed && (
          <div className="kanban-undo">
            <span className="kanban-undo-text">“{removed.task.title}” excluída</span>
            <button type="button" id="undo-remove" className="frosted" onClick={undoRemove}>Desfazer</button>
            <button type="button" className="pane-btn" aria-label="Dispensar aviso" onClick={() => setRemoved(null)}>
              <Icon name="close" size={14} />
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

interface CardValues { title: string; description: string; lane: Lane }

/** Cria ou edita uma tarefa. Na edição, a raia também pode ser trocada (alternativa a arrastar). */
function CardForm({ initial, onSubmit, onCancel }: {
  initial: Task | { lane: Lane }; onSubmit: (v: CardValues) => void; onCancel: () => void;
}) {
  const editing = "id" in initial ? initial : null;
  const [title, setTitle] = useState(editing?.title ?? "");
  const [description, setDescription] = useState(editing?.description ?? "");
  const [lane, setLane] = useState(initial.lane);

  return (
    <form
      className="kanban-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (title.trim()) onSubmit({ title, description, lane });
      }}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.preventDefault();
        onCancel();
      }}
    >
      <input aria-label="Título da tarefa" placeholder="Título" autoFocus value={title} onChange={(e) => setTitle(e.target.value)} />
      <textarea
        aria-label="Descrição da tarefa" placeholder="Descrição (opcional)" rows={3}
        value={description} onChange={(e) => setDescription(e.target.value)}
      />
      {editing && (
        <select aria-label="Raia" value={lane} onChange={(e) => setLane(e.target.value as Lane)}>
          {LANES.map((l) => <option key={l.id} value={l.id}>{l.title}</option>)}
        </select>
      )}
      <div className="kanban-form-actions">
        <button type="button" className="ghost" onClick={onCancel}>Cancelar</button>
        <button type="submit" className="kanban-btn" disabled={!title.trim()}>{editing ? "Salvar" : "Adicionar"}</button>
      </div>
    </form>
  );
}
