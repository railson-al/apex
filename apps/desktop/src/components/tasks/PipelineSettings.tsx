import { AGENTS, type AgentKind, type PermissionMode, type PipelineSettings, type PipelineStage, type StageConfig } from "../../lib/protocol";
import { PIPELINE_STAGES } from "../../lib/tasks";
import { AGENT_META } from "../common/AgentIcon";
import { AGENT_CAPS, effortsFor, useAgentModels } from "../threads/RunOptionsBar";

/** Mensagem de erro dos campos numéricos, ou `null` se válidos. */
export function pipelineError(p: PipelineSettings): string | null {
  if (!Number.isInteger(p.max_concurrent) || p.max_concurrent < 1) return "Execuções simultâneas deve ser um número inteiro ≥ 1.";
  if (!Number.isInteger(p.max_review_attempts) || p.max_review_attempts < 1) return "Tentativas de correção deve ser um número inteiro ≥ 1.";
  return null;
}

/**
 * Campos da seção "Pipeline de Tasks" das configurações. Cada etapa é um
 * conjunto de selects; "Padrão"/"Padrão da CLI" (valor vazio) = herdar.
 */
export function PipelineSettingsForm({ value, defaultAgent, onChange }: {
  value: PipelineSettings; defaultAgent: AgentKind; onChange: (p: PipelineSettings) => void;
}) {
  function setStage(stage: PipelineStage, patch: StageConfig) {
    onChange({ ...value, stages: { ...value.stages, [stage]: { ...value.stages[stage], ...patch } } });
  }

  return (
    <div className="pipeline-settings">
      <div className="pipeline-numbers">
        <label>Execuções simultâneas
          <input
            type="number" min={1} step={1} aria-label="Execuções simultâneas"
            aria-invalid={!(Number.isInteger(value.max_concurrent) && value.max_concurrent >= 1)}
            value={value.max_concurrent}
            onChange={(e) => onChange({ ...value, max_concurrent: Number(e.target.value) })}
          />
        </label>
        <label>Tentativas de correção no review
          <input
            type="number" min={1} step={1} aria-label="Tentativas de correção no review"
            aria-invalid={!(Number.isInteger(value.max_review_attempts) && value.max_review_attempts >= 1)}
            value={value.max_review_attempts}
            onChange={(e) => onChange({ ...value, max_review_attempts: Number(e.target.value) })}
          />
        </label>
      </div>

      <div className="pipeline-stages" role="group" aria-label="Configuração por etapa">
        {PIPELINE_STAGES.map((st) => (
          <StageCard
            key={st.value}
            label={st.label}
            defaultMode={st.defaultMode}
            lockedMode={st.value === "review"}
            cfg={value.stages[st.value] ?? {}}
            defaultAgent={defaultAgent}
            onChange={(patch) => setStage(st.value, patch)}
          />
        ))}
      </div>
    </div>
  );
}

export function StageCard({ label, defaultMode, cfg, defaultAgent, onChange, inherited = false, lockedMode = false }: {
  label: string; defaultMode: PermissionMode; cfg: StageConfig; defaultAgent: AgentKind;
  onChange: (patch: StageConfig) => void;
  inherited?: boolean; lockedMode?: boolean;
}) {
  const agent = cfg.agent ?? defaultAgent;
  const caps = AGENT_CAPS[agent];
  const models = useAgentModels(agent);
  const model = models.find((m) => m.id === cfg.model);
  const efforts = effortsFor(agent, model);

  function changeAgent(v: string) {
    // modelo e effort pertencem ao agente: limpa; o modo fica se o novo agente também o suporta
    const next: StageConfig = { agent: (v || null) as AgentKind | null, model: null, effort: null };
    const mode = cfg.permission_mode;
    next.permission_mode = mode && AGENT_CAPS[(v || defaultAgent) as AgentKind].modes.some((m) => m.value === mode) ? mode : null;
    onChange(next);
  }

  return (
    <section className="pipeline-stage-card" aria-label={`Etapa ${label}`}>
      <h5 className="pipeline-stage">{label}</h5>
      <div className="pipeline-grid">
        <label className="pipeline-field">Agente
          <select aria-label={`Agente da etapa ${label}`} value={cfg.agent ?? ""} onChange={(e) => changeAgent(e.target.value)}>
            <option value="">{inherited ? "Herdar" : "Padrão"}</option>
            {AGENTS.map((a) => <option key={a} value={a}>{AGENT_META[a].name}</option>)}
          </select>
        </label>
        <label className="pipeline-field">Modelo
          {caps.freeModel ? <input aria-label={`Modelo da etapa ${label}`} value={cfg.model ?? ""}
            placeholder={inherited ? "Herdar modelo" : "Padrão da CLI"}
            onChange={(e) => onChange({ model: e.target.value || null, effort: null })} /> : <select
            aria-label={`Modelo da etapa ${label}`} value={cfg.model ?? ""}
            onChange={(e) => onChange({ model: e.target.value || null, effort: null })}
          >
            <option value="">{inherited ? "Herdar modelo" : "Padrão da CLI"}</option>
            {models.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
            {cfg.model && !model && <option value={cfg.model}>{cfg.model}</option>}
          </select>}
        </label>
        <label className="pipeline-field">Esforço
          {efforts.length > 0 ? (
            <select
              aria-label={`Esforço da etapa ${label}`} value={cfg.effort ?? ""}
              onChange={(e) => onChange({ effort: (e.target.value || null) as StageConfig["effort"] })}
            >
              <option value="">{inherited ? "Herdar esforço" : "Padrão da CLI"}</option>
              {efforts.map((e) => <option key={e.value} value={e.value}>{e.label}</option>)}
            </select>
          ) : (
            <span className="pipeline-na muted small" aria-label={`Esforço da etapa ${label}: não suportado`}>não suportado</span>
          )}
        </label>
        <label className="pipeline-field">Modo
          <select
            aria-label={`Modo da etapa ${label}`} value={lockedMode ? "plan" : cfg.permission_mode ?? ""} disabled={lockedMode}
            onChange={(e) => onChange({ permission_mode: (e.target.value || null) as PermissionMode | null })}
          >
            <option value="">{inherited ? "Herdar modo" : `Padrão (${defaultMode})`}</option>
            {caps.modes.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
          </select>
          {lockedMode && <span className="muted small">Somente leitura (regra do Review).</span>}
        </label>
      </div>
    </section>
  );
}
