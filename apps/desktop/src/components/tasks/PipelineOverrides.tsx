import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { AGENTS, M, type ConfigSource, type EffectiveStage, type Project, type StageConfigs, type StageConfig, type Task } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { PIPELINE_STAGES, cleanStageConfig } from "../../lib/tasks";
import { StageCard } from "./PipelineSettings";
import { AGENT_META } from "../common/AgentIcon";
import { Modal } from "../common/Modal";
import type { TaskActions } from "./TaskDetail";
import { EFFORT, MODE } from "../threads/RunOptionsBar";

export function cleanConfigs(value: StageConfigs): StageConfigs {
  return Object.fromEntries(Object.entries(value).map(([stage, cfg]) => [stage, cleanStageConfig(cfg)])
    .filter(([, cfg]) => cfg !== undefined)) as StageConfigs;
}

export function taskConfigs(value: unknown): StageConfigs {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const entries = PIPELINE_STAGES.flatMap(({ value: stage }) => {
    const cfg = (value as Record<string, unknown>)[stage];
    if (!cfg || typeof cfg !== "object" || Array.isArray(cfg)) return [];
    const c = cfg as StageConfig;
    if ((c.agent != null && !AGENTS.includes(c.agent)) ||
        (c.model != null && typeof c.model !== "string") ||
        (c.effort != null && !EFFORT.some((e) => e.value === c.effort)) ||
        (c.permission_mode != null && !Object.hasOwn(MODE, c.permission_mode))) return [];
    return [[stage, c]];
  });
  return Object.fromEntries(entries) as StageConfigs;
}

const SOURCES: Record<ConfigSource, string> = {
  task: "Task", project: "Projeto", global: "Global", project_default: "Padrão do projeto",
  app_default: "Padrão do app", cli_default: "Padrão da CLI", stage_default: "Padrão da etapa", enforced: "Regra do Review",
};

/** O daemon é a fonte da resolução e da origem dos campos, inclusive no preview. */
export function PipelineOverrides({ projectId, scope, value, onChange, disabled }: {
  projectId: string; scope: "task" | "project"; value: StageConfigs;
  onChange: (config: StageConfigs) => void; disabled?: boolean;
}) {
  const api = useApi();
  const serialized = JSON.stringify(cleanConfigs(value));
  const effective = useAsync(() => api.call<EffectiveStage[]>(M.PIPELINE_RESOLVE, {
    project_id: projectId, [scope === "task" ? "task_config" : "project_config"]: JSON.parse(serialized),
  }), [api, projectId, scope, serialized]);
  useEffect(() => api.onNotification((n) => {
    if ((n.method === M.EV_PROJECT_UPDATED && n.params.project?.id === projectId) || n.method === M.EV_SETTINGS_UPDATED) void effective.reload();
  }), [api, projectId, effective.reload]);

  function setStage(stage: keyof StageConfigs, patch: StageConfig) {
    onChange({ ...value, [stage]: { ...value[stage], ...patch } });
  }

  return (
    <fieldset className="pipeline-overrides" disabled={disabled}>
      <p className="muted small">Task → Projeto → Global. Campos herdados usam o próximo nível. Alterações valem ao iniciar a próxima etapa.</p>
      {effective.error && <p className="error small">Não foi possível consultar a configuração efetiva: {effective.error}</p>}
      {PIPELINE_STAGES.map((stage) => {
        const resolved = effective.data?.find((r) => r.stage === stage.value);
        return <div key={stage.value} className="pipeline-override-stage">
          <StageCard label={stage.label} defaultMode={stage.defaultMode} cfg={value[stage.value] ?? {}}
            defaultAgent={resolved?.agent ?? "claude"} inherited lockedMode={stage.value === "review"}
            onChange={(patch) => setStage(stage.value, patch)} />
          {resolved && <div className="pipeline-effective" aria-label={`Configuração efetiva de ${stage.label}`}>
            <strong className="small">Configuração efetiva</strong>
            <dl>{([
              ["agent", "Agente", AGENT_META[resolved.agent].name],
              ["model", "Modelo", resolved.options.model ?? "Padrão da CLI"],
              ["effort", "Esforço", resolved.options.effort ?? "Padrão da CLI"],
              ["permission_mode", "Modo", resolved.options.permission_mode ?? stage.defaultMode],
            ] as const).map(([key, label, selected]) => <div key={key}>
              <dt>{label}</dt><dd>{selected} <span className="muted small">· {SOURCES[resolved.sources[key]]}</span></dd>
            </div>)}</dl>
          </div>}
        </div>;
      })}
      <button type="button" className="ghost small-btn" onClick={() => onChange({})}>Usar configuração herdada</button>
    </fieldset>
  );
}

export function ProjectPipelineDialog({ project, onClose, onSaved }: {
  project: Project; onClose: () => void; onSaved?: () => void;
}) {
  const api = useApi();
  const [config, setConfig] = useState<StageConfigs>(project.pipeline_config ?? {});
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  async function save() {
    setSaving(true); setError(null);
    try {
      const cleaned = cleanConfigs(config);
      await api.call(M.PROJECT_UPDATE_META, { id: project.id, pipeline_config: Object.keys(cleaned).length ? cleaned : null });
      onSaved?.(); onClose();
    } catch (e) { setError(String(e)); }
    finally { setSaving(false); }
  }
  return <Modal title={`Agentes do projeto ${project.name}`} onClose={onClose} wide className="pipeline-config-modal">
    {error && <div className="error" role="alert">{error}</div>}
    <div className="pipeline-config-body"><PipelineOverrides scope="project" projectId={project.id} value={config} onChange={setConfig} disabled={saving} /></div>
    <div className="row end"><button type="button" className="ghost" onClick={onClose}>Cancelar</button>
      <button type="button" disabled={saving} onClick={() => void save()}>Salvar agentes do projeto</button></div>
  </Modal>;
}

export function TaskPipelineConfig({ task, actions }: { task: Task; actions: TaskActions }) {
  const [open, setOpen] = useState(false);
  const [config, setConfig] = useState<StageConfigs>(() => taskConfigs(task.agent_config));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const serialized = JSON.stringify(task.agent_config ?? null);
  useEffect(() => setConfig(taskConfigs(JSON.parse(serialized))), [serialized]);
  async function save() {
    setSaving(true); setError(null); setSaved(false);
    try {
      const cleaned = cleanConfigs(config);
      await actions.update(task.id, { agent_config: Object.keys(cleaned).length ? cleaned : null });
      setSaved(true);
    } catch (e) { setError(String(e)); }
    finally { setSaving(false); }
  }
  return <section className="task-section">
    <button type="button" className="frosted" aria-expanded={open} onClick={() => setOpen(!open)}>Agentes da task</button>
    {open && <>
      <PipelineOverrides scope="task" projectId={task.project_id} value={config} onChange={(v) => { setConfig(v); setSaved(false); }} disabled={saving} />
      {error && <p className="error" role="alert">{error}</p>}
      {saved && <p className="muted small" role="status">Configuração salva.</p>}
      <button type="button" disabled={saving} onClick={() => void save()}>Salvar agentes da task</button>
    </>}
  </section>;
}
