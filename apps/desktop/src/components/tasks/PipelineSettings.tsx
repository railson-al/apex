import { type AgentKind, type PermissionMode, type PipelineSettings, type PipelineStage, type StageConfig } from "../../lib/protocol";
import { PIPELINE_STAGES } from "../../lib/tasks";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { ModelPicker } from "../threads/ModelPicker";
import { AGENT_CAPS, EFFORT, effortsFor, useAgentModels } from "../../lib/agentCaps";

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

/** Seletor único de agente, modelo e esforço: escolher um modelo numa aba define o agente. */
function AgentModelPicker({ label, cfg, defaultAgent, inherited, onChange }: {
  label: string; cfg: StageConfig; defaultAgent: AgentKind; inherited: boolean; onChange: (patch: StageConfig) => void;
}) {
  const agent = cfg.agent ?? defaultAgent;
  const model = useAgentModels(agent).find((m) => m.id === cfg.model);
  const efforts = effortsFor(agent, model);

  /** Define agente (+ modelo); trocar de agente zera modelo/esforço e mantém o modo se o novo agente o aceita. */
  function pick(picked: AgentKind, model: string | null) {
    if (inherited && !model && !cfg.agent && picked === defaultAgent) return onChange({ agent: null, model: null, effort: null });
    if (picked === agent) return onChange({ agent: cfg.agent ?? null, model, effort: null });
    const mode = cfg.permission_mode;
    onChange({
      agent: picked === defaultAgent && !inherited ? null : picked, model, effort: null,
      permission_mode: mode && AGENT_CAPS[picked].modes.some((m) => m.value === mode) ? mode : null,
    });
  }

  return (
    <ModelPicker
      label={`Modelo da etapa ${label}`}
      className="stage-model-menu"
      agent={agent} model={cfg.model} effort={cfg.effort}
      defaultOption={inherited
        ? { label: "Herdar agente e modelo", hint: "Usa o próximo nível da configuração" }
        : { label: "Modelo padrão", hint: "O que a CLI usa por padrão" }}
      onPick={pick}
      onEffort={(effort) => onChange({ effort })}
      effortLabel={`Esforço da etapa ${label}`}
      effortDefault={inherited ? "Herdar" : "Padrão"}
      trigger={<>
        <AgentIcon agent={agent} size={14} />
        <span className="model-name">{AGENT_META[agent].name} · {model?.label ?? cfg.model ?? (cfg.agent || !inherited ? "Modelo padrão" : "Herdar")}</span>
        {efforts.length > 0 && cfg.effort && <span className="model-effort">{EFFORT.find((e) => e.value === cfg.effort)?.label}</span>}
      </>}
    />
  );
}

export function StageCard({ label, defaultMode, cfg, defaultAgent, onChange, inherited = false, lockedMode = false }: {
  label: string; cfg: StageConfig; defaultMode: PermissionMode; defaultAgent: AgentKind;
  onChange: (patch: StageConfig) => void;
  inherited?: boolean; lockedMode?: boolean;
}) {
  const caps = AGENT_CAPS[cfg.agent ?? defaultAgent];
  return (
    <section className="pipeline-stage-card" aria-label={`Etapa ${label}`}>
      <h5 className="pipeline-stage">{label}</h5>
      <div className="pipeline-grid">
        <div className="pipeline-field">Agente e modelo
          <AgentModelPicker label={label} cfg={cfg} defaultAgent={defaultAgent} inherited={inherited} onChange={onChange} />
        </div>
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
