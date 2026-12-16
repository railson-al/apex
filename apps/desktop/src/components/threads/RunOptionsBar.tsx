import { Menu } from "../common/Menu";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";
import { AGENT_CAPS, EFFORT, effortsFor, useAgentModels, withModel, type Choice } from "../../lib/agentCaps";
import { openSettings } from "../../lib/settingsNav";
import type { AgentKind, PermissionMode, RunOptions } from "../../lib/protocol";
import { ModelPicker } from "./ModelPicker";

const MODE_ICON: Record<PermissionMode, string> = {
  bypass_permissions: "M12 3l7 3v5c0 4.5-3 8.5-7 10-4-1.5-7-5.5-7-10V6zM12 8v5M12 16v.01",
  auto: "M12 3l7 3v5c0 4.5-3 8.5-7 10-4-1.5-7-5.5-7-10V6zM10 10l-2 2 2 2M14 10l2 2-2 2",
  accept_edits: "M4 20h4L19 9l-4-4L4 16zM14 6l4 4",
  plan: "M8 4h8M6 8h12M6 12h12M6 16h8M6 20h5",
  // mão espalmada
  default: "M8 11V5.5a1.5 1.5 0 0 1 3 0V10M11 9.5V4a1.5 1.5 0 0 1 3 0v6M14 9.5V5.5a1.5 1.5 0 0 1 3 0V13M8 11a1.5 1.5 0 0 0-3 0v2.5C5 18 8 21 12 21s6-2.5 6-7.5V13",
};

function ModeIcon({ mode }: { mode: PermissionMode }) {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d={MODE_ICON[mode]} />
    </svg>
  );
}

const MODE_TONE: Partial<Record<PermissionMode, string>> = { bypass_permissions: "danger", plan: "calm" };

/**
 * Seletor completo de um agente: modelo, esforço, velocidade e modo de operação
 * num só popover. Usado no composer e nos padrões por agente das Configurações.
 */
export function RunOptionsPicker({ agent, value, onChange, disabled, label = "Modelo", manage }: {
  agent: AgentKind; value: RunOptions; onChange: (o: RunOptions) => void; disabled?: boolean; label?: string;
  /** Mostra o atalho para as configurações de agentes. */
  manage?: boolean;
}) {
  const caps = AGENT_CAPS[agent];
  const models = useAgentModels(agent);
  const selected = models.find((m) => m.id === value.model);
  const efforts = effortsFor(agent, selected);
  const mode = caps.modes.find((m) => m.value === value.permission_mode) ?? caps.modes[0];
  const agentName = AGENT_META[agent].name;
  const hintOf = (m: Choice<PermissionMode>) => m.hint?.replaceAll("{a}", agentName);

  function setFast(fast: boolean) {
    const next: RunOptions = { ...value, fast };
    if (!fast) delete next.fast;
    onChange(next);
  }

  return (
    <ModelPicker
      label={label}
      agent={agent} model={value.model} effort={value.effort}
      agents={[agent]}
      lockedHint={`Esta seleção é do ${agentName}. Crie outra thread para usar outra assinatura.`}
      defaultOption={{ label: "Modelo padrão", hint: "O que a CLI usa por padrão" }}
      onPick={(_, model, list) => onChange(withModel(agent, value, model, list))}
      onEffort={(effort) => onChange({ ...value, effort: effort ?? undefined })}
      onManage={manage ? () => openSettings("agents") : undefined}
      disabled={disabled}
      title={`Modo: ${mode.label}`}
      trigger={
        <>
          <AgentIcon agent={agent} size={14} />
          <span className="model-name">{selected?.label ?? value.model ?? "Modelo padrão"}</span>
          {efforts.length > 0 && <span className="model-effort">{EFFORT.find((e) => e.value === value.effort)?.label ?? value.effort}</span>}
          {value.fast && <Icon name="zap" size={12} label="Modo rápido" />}
          {/* o modo fica à vista: "Acesso total" não pode passar despercebido */}
          <span className={`mode-mark ${MODE_TONE[mode.value] ?? ""}`}><ModeIcon mode={mode.value} /></span>
        </>
      }
      footer={
        <>
          {caps.fast && (
            <div className="mp-speed" role="radiogroup" aria-label="Velocidade">
              <button type="button" role="radio" aria-checked={!value.fast} onClick={() => setFast(false)}>Padrão</button>
              <button
                type="button" role="radio" aria-checked={!!value.fast} onClick={() => setFast(true)}
                title="Responde mais rápido e consome mais da assinatura. Depende do modelo e do seu plano."
              ><Icon name="zap" size={13} />Rápido</button>
            </div>
          )}
          <Menu
            label="Modo de operação"
            className={`mode-menu ${MODE_TONE[mode.value] ?? ""}`}
            title={hintOf(mode)}
            align="end"
            hideTitle
            value={mode.value}
            options={caps.modes.map((m) => ({ ...m, hint: hintOf(m), tone: MODE_TONE[m.value], icon: <ModeIcon mode={m.value} /> }))}
            onChange={(v) => onChange({ ...value, permission_mode: v as PermissionMode })}
            trigger={<><ModeIcon mode={mode.value} /><span>{mode.label}</span></>}
          />
        </>
      }
    />
  );
}

export function RunOptionsBar({ context, ...picker }: {
  agent: AgentKind; value: RunOptions; onChange: (o: RunOptions) => void; disabled?: boolean;
  /** Conteúdo à esquerda do seletor (ex.: worktree/branch da thread). */
  context?: React.ReactNode;
}) {
  return (
    <div className="run-options" role="group" aria-label="Opções do agente">
      {context}
      <span className="run-options-spacer" />
      <RunOptionsPicker {...picker} manage />
    </div>
  );
}
