import { useState, type FormEvent } from "react";
import { Modal } from "../common/Modal";
import { Icon } from "../common/Icon";
import type { Project, StageConfigs, Task, TaskCreateParams, TaskPriority } from "../../lib/protocol";
import { CREATE_STAGES, PRIORITY_OPTIONS, baseName } from "../../lib/tasks";
import { pickFiles } from "../../lib/pickFiles";
import { BranchPicker } from "./BranchPicker";
import { PipelineOverrides, cleanConfigs } from "./PipelineOverrides";

/**
 * Nova task: cria com `task.create` e depois anexa cada arquivo com `task.attach`.
 * Com anexos, só entra na fila depois que todos forem enviados.
 * Se um anexo falhar, a task permanece no Backlog e o diálogo mostra o erro.
 */
export function NewTaskDialog({ projects, initialProjectId, create, attach, move, onClose }: {
  projects: Project[];
  initialProjectId: string | null;
  create: (p: TaskCreateParams) => Promise<Task>;
  attach: (taskId: string, path: string) => Promise<unknown>;
  move: (id: string, stage: "todo") => Promise<void>;
  onClose: () => void;
}) {
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [projectId, setProjectId] = useState(initialProjectId ?? projects[0]?.id ?? "");
  const [baseBranch, setBaseBranch] = useState("");
  const [priority, setPriority] = useState<TaskPriority>("medium");
  const [stage, setStage] = useState<"backlog" | "todo">("backlog");
  const [configuring, setConfiguring] = useState(false);
  const [agentConfig, setAgentConfig] = useState<StageConfigs>({});
  const [files, setFiles] = useState<string[]>([]);
  const [saving, setSaving] = useState(false);
  const [created, setCreated] = useState<Task | null>(null);
  const [error, setError] = useState<string | null>(null);

  const project = projects.find((p) => p.id === projectId) ?? null;
  const canSubmit = !saving && !!title.trim() && !!project;

  async function addFiles() {
    try {
      const picked = await pickFiles();
      setFiles((prev) => [...prev, ...picked.filter((p) => !prev.includes(p))]);
    } catch (e) {
      setError(String(e));
    }
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (created) {
      onClose();
      return;
    }
    if (!canSubmit || !project) return;
    setSaving(true);
    setError(null);
    const enqueueAfterAttachments = stage === "todo" && files.length > 0;
    let task: Task;
    try {
      task = await create({
        project_id: project.id,
        title: title.trim(),
        description: description.trim(),
        ...(baseBranch.trim() ? { base_branch: baseBranch.trim() } : {}),
        priority,
        stage: enqueueAfterAttachments ? "backlog" : stage,
        ...(Object.keys(cleanConfigs(agentConfig)).length ? { agent_config: cleanConfigs(agentConfig) } : {}),
      });
    } catch (err) {
      setError(String(err));
      setSaving(false);
      return;
    }
    setCreated(task);
    const failed: string[] = [];
    for (const f of files) {
      try {
        await attach(task.id, f);
      } catch (err) {
        failed.push(`${baseName(f)} (${String(err)})`);
      }
    }
    if (failed.length) {
      setError(`Task #${task.number} criada no Backlog, mas não foi possível anexar: ${failed.join("; ")}`);
    } else {
      try {
        if (enqueueAfterAttachments) await move(task.id, "todo");
        onClose();
      } catch (err) {
        setError(`Task #${task.number} criada com anexos no Backlog, mas não foi possível iniciar: ${String(err)}`);
      }
    }
    setSaving(false);
  }

  return (
    <Modal title="Nova task" onClose={onClose} wide className="task-create-modal">
      <form className="task-form" onSubmit={(e) => void submit(e)}>
        {error && <div className="error">{error}</div>}
        {projects.length === 0 && <p className="muted small">Importe um projeto primeiro.</p>}

        <label className="task-title-field"><span>Título</span>
          <input
            aria-label="Título"
            placeholder="Título da task"
            autoFocus
            required
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            disabled={!!created}
          />
        </label>

        <div className="task-props">
          <label>Projeto
            <select
              aria-label="Projeto"
              value={projectId}
              disabled={!!created || projects.length === 0}
              onChange={(e) => { setProjectId(e.target.value); setBaseBranch(""); }}
            >
              {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>

          <label>Branch base
            <BranchPicker
              id="task-base-branch"
              root={project?.path ?? null}
              value={baseBranch}
              onChange={setBaseBranch}
            />
          </label>

          <label>Prioridade
            <select aria-label="Prioridade" value={priority} onChange={(e) => setPriority(e.target.value as TaskPriority)} disabled={!!created}>
              {PRIORITY_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
            </select>
          </label>

          <label>Status inicial
            <select aria-label="Status inicial" value={stage} onChange={(e) => setStage(e.target.value as "backlog" | "todo")} disabled={!!created}>
              {CREATE_STAGES.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
            </select>
          </label>
        </div>

        <label className="task-desc-field"><span>Descrição</span>
          <textarea
            aria-label="Descrição"
            placeholder="Markdown. Descreva o objetivo, o contexto e critérios de aceite."
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            disabled={!!created}
          />
        </label>

        <button type="button" className="frosted" aria-expanded={configuring} disabled={!!created} onClick={() => setConfiguring(!configuring)}>Agentes desta task</button>
        {configuring && project && <PipelineOverrides scope="task" projectId={project.id} value={agentConfig} onChange={setAgentConfig} disabled={!!created || saving} />}

        <div className="task-files-field">
          <div className="task-files-head">
            <span className="task-field-label">Anexos</span>
            <button type="button" className="frosted small-btn" onClick={() => void addFiles()} disabled={!!created}>
              <Icon name="paperclip" size={14} /> Adicionar anexos
            </button>
          </div>
          {files.length > 0 && (
            <ul className="task-files">
              {files.map((f) => (
                <li key={f} title={f}>
                  <span className="task-file-name">{baseName(f)}</span>
                  <button
                    type="button"
                    className="ghost icon-btn"
                    aria-label={`Remover ${baseName(f)}`}
                    onClick={() => setFiles((prev) => prev.filter((p) => p !== f))}
                    disabled={!!created}
                  >
                    <Icon name="close" size={12} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="row end">
          <button type="button" className="ghost" onClick={onClose}>Cancelar</button>
          <button type="submit" disabled={created ? saving : !canSubmit}>
            {created ? "Fechar" : saving ? "Criando…" : "Criar task"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
