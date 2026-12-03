import type { AgentKind, Effort, PermissionMode, RunOptions } from "../../lib/protocol";

interface Choice<T extends string> { value: T; label: string; hint?: string }

const MODE: Record<PermissionMode, Choice<PermissionMode>> = {
  bypass_permissions: { value: "bypass_permissions", label: "Aprovar tudo", hint: "Executa qualquer ação sem perguntar" },
  auto: { value: "auto", label: "Aprovar por mim", hint: "O agente decide o que é seguro aprovar" },
  accept_edits: { value: "accept_edits", label: "Aceitar edições", hint: "Edita arquivos sem perguntar; o resto é negado" },
  plan: { value: "plan", label: "Planejamento", hint: "Só lê e propõe um plano, sem alterar nada" },
  default: { value: "default", label: "Padrão", hint: "Ações que pediriam aprovação são negadas" },
};

const EFFORT: Choice<Effort>[] = [
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "xhigh", label: "XHigh" },
  { value: "max", label: "Max" },
];

interface AgentCaps {
  modes: Choice<PermissionMode>[];
  /** Lista fechada (select) ou sugestões para campo livre (`freeModel`). */
  models: Choice<string>[];
  freeModel?: boolean;
  modelPlaceholder?: string;
  efforts: Choice<Effort>[];
  defaults: RunOptions;
}

/** O que cada CLI suporta — mantenha em sincronia com `crates/asaf-agents/src/adapters.rs`. */
export const AGENT_CAPS: Record<AgentKind, AgentCaps> = {
  claude: {
    modes: [MODE.bypass_permissions, MODE.auto, MODE.accept_edits, MODE.plan],
    models: [
      { value: "opus", label: "Opus" },
      { value: "sonnet", label: "Sonnet" },
      { value: "haiku", label: "Haiku" },
      { value: "fable", label: "Fable" },
    ],
    efforts: EFFORT,
    defaults: { permission_mode: "auto", effort: "medium" },
  },
  codex: {
    modes: [MODE.bypass_permissions, MODE.auto, MODE.accept_edits, MODE.plan],
    models: [
      { value: "gpt-6.2-sol", label: "GPT-6.2-Sol" },
      { value: "gpt-6.2-astra", label: "GPT-6.2-Astra" },
      { value: "gpt-6.1-terra", label: "GPT-6.1 Terra" },
      { value: "gpt-6-luna", label: "GPT-6-Luna" },
      { value: "gpt-5.5", label: "GPT-5.5" },
    ],
    efforts: EFFORT,
    defaults: { permission_mode: "auto", effort: "medium" },
  },
  gemini: {
    modes: [MODE.bypass_permissions, MODE.accept_edits, MODE.plan, MODE.default],
    models: [
      { value: "gemini-2.5-pro", label: "gemini-2.5-pro" },
      { value: "gemini-2.5-flash", label: "gemini-2.5-flash" },
    ],
    freeModel: true,
    modelPlaceholder: "Modelo padrão",
    efforts: [],
    defaults: { permission_mode: "accept_edits" },
  },
  opencode: {
    modes: [MODE.bypass_permissions, MODE.plan, MODE.default],
    models: [],
    freeModel: true,
    modelPlaceholder: "provedor/modelo (padrão)",
    efforts: [],
    defaults: { permission_mode: "default" },
  },
};

const key = (threadId: string) => `asaf.runOptions.${threadId}`;

/** Opções salvas da thread, descartando o que o agente não suporta. */
export function loadRunOptions(threadId: string, agent: AgentKind): RunOptions {
  const caps = AGENT_CAPS[agent];
  let saved: RunOptions = {};
  try {
    const raw = localStorage.getItem(key(threadId));
    if (raw) saved = JSON.parse(raw);
  } catch { /* storage indisponível ou corrompido */ }
  const o: RunOptions = { ...caps.defaults, ...saved };
  if (!caps.modes.some((m) => m.value === o.permission_mode)) o.permission_mode = caps.defaults.permission_mode;
  if (!caps.efforts.some((e) => e.value === o.effort)) o.effort = caps.defaults.effort;
  if (!o.effort) delete o.effort;
  if (!o.model) delete o.model;
  return o;
}

export function saveRunOptions(threadId: string, o: RunOptions) {
  try { localStorage.setItem(key(threadId), JSON.stringify(o)); } catch { /* sem storage: só nesta sessão */ }
}

export function RunOptionsBar({ agent, value, onChange, disabled }: {
  agent: AgentKind; value: RunOptions; onChange: (o: RunOptions) => void; disabled?: boolean;
}) {
  const caps = AGENT_CAPS[agent];
  const mode = caps.modes.find((m) => m.value === value.permission_mode);
  const listId = `models-${agent}`;
  return (
    <div className="run-options" role="group" aria-label="Opções do agente">
      <select
        aria-label="Modo de operação"
        title={mode?.hint}
        disabled={disabled}
        value={value.permission_mode ?? ""}
        onChange={(e) => onChange({ ...value, permission_mode: e.target.value as PermissionMode })}
      >
        {caps.modes.map((m) => <option key={m.value} value={m.value} title={m.hint}>{m.label}</option>)}
      </select>
      {caps.freeModel ? (
        <>
          <input
            aria-label="Modelo"
            list={caps.models.length ? listId : undefined}
            placeholder={caps.modelPlaceholder}
            disabled={disabled}
            value={value.model ?? ""}
            onChange={(e) => onChange({ ...value, model: e.target.value.trim() || undefined })}
          />
          {caps.models.length > 0 && (
            <datalist id={listId}>{caps.models.map((m) => <option key={m.value} value={m.value} />)}</datalist>
          )}
        </>
      ) : (
        <select
          aria-label="Modelo"
          disabled={disabled}
          value={value.model ?? ""}
          onChange={(e) => onChange({ ...value, model: e.target.value || undefined })}
        >
          <option value="">Modelo padrão</option>
          {caps.models.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
        </select>
      )}
      {caps.efforts.length > 0 && (
        <select
          aria-label="Effort"
          disabled={disabled}
          value={value.effort ?? ""}
          onChange={(e) => onChange({ ...value, effort: e.target.value as Effort })}
        >
          {caps.efforts.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
        </select>
      )}
    </div>
  );
}
