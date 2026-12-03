import { useEffect, useState } from "react";
import { useApi, type Api } from "../../lib/api";
import { M, type AgentKind, type AgentModels, type Effort, type ModelInfo, type PermissionMode, type RunOptions } from "../../lib/protocol";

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
  /** Lista fixa: fallback quando a CLI não informa seus modelos. */
  models: Choice<string>[];
  /** A CLI lista os próprios modelos (`agent.models`). */
  liveModels?: boolean;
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
    liveModels: true,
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
    liveModels: true,
    freeModel: true,
    modelPlaceholder: "provedor/modelo (padrão)",
    efforts: [],
    defaults: { permission_mode: "default" },
  },
};

// Uma consulta por agente por sessão do app; falhas não ficam em cache.
const modelCache = new Map<AgentKind, Promise<ModelInfo[]>>();

/** Para testes. */
export function resetModelCache() { modelCache.clear(); }

function fetchModels(api: Api, agent: AgentKind): Promise<ModelInfo[]> {
  let p = modelCache.get(agent);
  if (!p) {
    p = api.call<AgentModels>(M.AGENT_MODELS, { agent }).then((r) => {
      if (!r.models.length) throw new Error(r.error ?? "sem modelos");
      return r.models;
    });
    p.catch(() => modelCache.delete(agent));
    modelCache.set(agent, p);
  }
  return p;
}

/** Modelos lidos da CLI ou, se não der, a lista fixa do app. */
export function useAgentModels(agent: AgentKind): ModelInfo[] {
  const api = useApi();
  const caps = AGENT_CAPS[agent];
  const fallback = caps.models.map((m) => ({ id: m.value, label: m.label, efforts: [] }));
  const [live, setLive] = useState<{ agent: AgentKind; models: ModelInfo[] } | null>(null);
  useEffect(() => {
    if (!caps.liveModels) return;
    let alive = true;
    fetchModels(api, agent).then(
      (models) => { if (alive) setLive({ agent, models }); },
      () => { /* fallback: lista fixa */ },
    );
    return () => { alive = false; };
  }, [api, agent, caps.liveModels]);
  return live?.agent === agent ? live.models : fallback;
}

/** Efforts válidos para o modelo escolhido (o modelo pode aceitar só parte deles). */
export function effortsFor(agent: AgentKind, model: ModelInfo | undefined): Choice<Effort>[] {
  const all = AGENT_CAPS[agent].efforts;
  if (!model?.efforts.length) return all;
  return all.filter((e) => model.efforts.includes(e.value));
}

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
  const models = useAgentModels(agent);
  const selected = models.find((m) => m.id === value.model);
  const efforts = effortsFor(agent, selected);
  const mode = caps.modes.find((m) => m.value === value.permission_mode);
  const listId = `models-${agent}`;

  function setModel(model: string | undefined) {
    const next: RunOptions = { ...value, model };
    if (!model) delete next.model;
    // effort que o novo modelo não aceita → medium, ou o mais próximo disponível
    const allowed = effortsFor(agent, models.find((m) => m.id === model));
    if (next.effort && allowed.length && !allowed.some((e) => e.value === next.effort)) {
      next.effort = allowed.some((e) => e.value === "medium") ? "medium" : allowed[allowed.length - 1].value;
    }
    onChange(next);
  }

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
            list={models.length ? listId : undefined}
            placeholder={caps.modelPlaceholder}
            disabled={disabled}
            value={value.model ?? ""}
            onChange={(e) => setModel(e.target.value.trim() || undefined)}
          />
          {models.length > 0 && (
            <datalist id={listId}>{models.map((m) => <option key={m.id} value={m.id} />)}</datalist>
          )}
        </>
      ) : (
        <select
          aria-label="Modelo"
          disabled={disabled}
          value={value.model ?? ""}
          onChange={(e) => setModel(e.target.value || undefined)}
        >
          <option value="">Modelo padrão</option>
          {models.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          {/* modelo salvo que a CLI deixou de listar: mantém visível em vez de trocar calado */}
          {value.model && !selected && <option value={value.model}>{value.model}</option>}
        </select>
      )}
      {efforts.length > 0 && (
        <select
          aria-label="Effort"
          disabled={disabled}
          value={value.effort ?? ""}
          onChange={(e) => onChange({ ...value, effort: e.target.value as Effort })}
        >
          {efforts.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
          {value.effort && !efforts.some((e) => e.value === value.effort) && (
            <option value={value.effort}>{value.effort}</option>
          )}
        </select>
      )}
    </div>
  );
}
