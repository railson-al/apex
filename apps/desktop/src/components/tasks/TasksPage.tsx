import { useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import "./tasks.css";
import { Icon } from "../common/Icon";
import {
  LANES,
  addTask,
  loadTasks,
  moveTask,
  removeTask,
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
  const [editDraft, setEditDraft] = useState("");
  // Guarda o card em edição para evitar que o blur salve depois de Enter/Esc.
  const editingRef = useRef<string | null>(null);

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

  const startEdit = (task: Task) => {
    editingRef.current = task.id;
    setEditingId(task.id);
    setEditDraft(task.title);
  };

  const commitEdit = () => {
    const id = editingRef.current;
    if (!id) return;
    editingRef.current = null;
    setEditingId(null);
    const title = editDraft;
    setTasks((prev) => updateTask(prev, id, { title }));
  };

  const cancelEdit = () => {
    editingRef.current = null;
    setEditingId(null);
  };

  const total = tasks.length;

  return (
    <div className="kanban">
      <header className="kanban-header">
        <Icon name="tasks" size={20} className="kanban-header-icon" />
        <h1 className="kanban-title">Tasks</h1>
        <span className="kanban-subtitle">
          {total} {total === 1 ? "card" : "cards"}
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
                <span className="kanban-count" aria-label={`${laneTasks.length} cards`}>
                  {laneTasks.length}
                </span>
              </header>

              <div className="kanban-cards">
                {laneTasks.length === 0 && <p className="kanban-empty">Nenhum card</p>}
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
                      <input
                        className="kanban-card-edit"
                        aria-label="Título do card"
                        autoFocus
                        value={editDraft}
                        onChange={(e) => setEditDraft(e.target.value)}
                        onBlur={commitEdit}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.preventDefault();
                            commitEdit();
                          } else if (e.key === "Escape") {
                            e.preventDefault();
                            cancelEdit();
                          }
                        }}
                      />
                    ) : (
                      <h3
                        className="kanban-card-title"
                        title="Duplo clique para editar"
                        onDoubleClick={() => startEdit(task)}
                      >
                        {task.title}
                      </h3>
                    )}
                    {task.description && <p className="kanban-card-desc">{task.description}</p>}
                    <button
                      type="button"
                      className="kanban-card-delete"
                      aria-label="Excluir card"
                      title="Excluir card"
                      onClick={() => setTasks((prev) => removeTask(prev, task.id))}
                    >
                      <Icon name="trash" size={14} />
                    </button>
                  </article>
                ))}
              </div>

              <div className="kanban-lane-foot">
                {addingLane === lane.id ? (
                  <NewCardForm
                    onCancel={() => setAddingLane(null)}
                    onSubmit={(title, description) => {
                      setTasks((prev) => addTask(prev, { title, description, lane: lane.id }));
                      setAddingLane(null);
                    }}
                  />
                ) : (
                  <button type="button" className="kanban-add" onClick={() => setAddingLane(lane.id)}>
                    <Icon name="plus" size={14} />
                    <span>Adicionar card</span>
                  </button>
                )}
              </div>
            </section>
          );
        })}
      </div>
    </div>
  );
}

function NewCardForm({
  onSubmit,
  onCancel,
}: {
  onSubmit: (title: string, description: string) => void;
  onCancel: () => void;
}) {
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");

  const submit = () => {
    if (!title.trim()) return;
    onSubmit(title, description);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      onCancel();
    }
  };

  return (
    <form
      className="kanban-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onKeyDown={onKeyDown}
    >
      <input
        className="kanban-form-title"
        aria-label="Título do card"
        placeholder="Título"
        autoFocus
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            submit();
          }
        }}
      />
      <textarea
        className="kanban-form-desc"
        aria-label="Descrição do card"
        placeholder="Descrição (opcional)"
        rows={3}
        value={description}
        onChange={(e) => setDescription(e.target.value)}
      />
      <div className="kanban-form-actions">
        <button type="button" className="ghost" onClick={onCancel}>
          Cancelar
        </button>
        <button type="submit" className="kanban-btn" disabled={!title.trim()}>
          Adicionar
        </button>
      </div>
    </form>
  );
}
