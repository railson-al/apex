import { useEffect, useState } from "react";
import { useApi, type Api } from "./api";
import { getPrefs } from "./prefs";
import { M, type AgentKind, type AgentModels, type Effort, type ModelInfo, type PermissionMode, type RunOptions } from "./protocol";

export interface Choice<T extends string> { value: T; label: string; hint?: string }

// `{a}` vira o nome do agente na hora de exibir.
export const MODE: Record<PermissionMode, Choice<PermissionMode>> = {
  plan: { value: "plan", label: "Planejamento", hint: "{a} só lê o projeto e propõe um plano, sem alterar nada" },
  default: { value: "default", label: "Pedir aprovação", hint: "Ações que precisariam da sua aprovação são negadas" },
  accept_edits: { value: "accept_edits", label: "Aceitar edições", hint: "{a} edita arquivos sem perguntar; comandos e outras ações são negados" },
  auto: { value: "auto", label: "Aprovar por mim", hint: "Modo automático: {a} aprova o que é seguro e bloqueia o resto" },
  bypass_permissions: { value: "bypass_permissions", label: "Acesso total", hint: "{a} executa qualquer ação sem perguntar, com acesso total ao seu computador" },
};

export const EFFORT: Choice<Effort>[] = [
  { value: "low", label: "Baixo" },
  { value: "medium", label: "Médio" },
  { value: "high", label: "Alto" },
  { value: "xhigh", label: "Extra alto" },
  { value: "max", label: "Máximo" },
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
  /** Aceita o modo rápido (`RunOptions.fast`). */
  fast?: boolean;
  defaults: RunOptions;
}

/** O que cada CLI suporta — mantenha em sincronia com `crates/apex-agents/src/adapters.rs`. */
export const AGENT_CAPS: Record<AgentKind, AgentCaps> = {
  claude: {
    modes: [MODE.plan, MODE.accept_edits, MODE.auto, MODE.bypass_permissions],
    models: [
      { value: "claude-opus-5-5", label: "Opus 5.5", hint: "Para trabalho complexo e tarefas do dia a dia" },
      { value: "claude-sonnet-5-5", label: "Sonnet 5.5", hint: "Mais eficiente para tarefas simples" },
      { value: "claude-fable-5-2", label: "Fable 5.2", hint: "Para os desafios mais difíceis" },
      { value: "claude-haiku-5-5", label: "Haiku 5.5", hint: "O mais rápido, para respostas curtas" },
      { value: "claude-fable-5-1", label: "Fable 5.1", hint: "Para tarefas longas e mais difíceis" },
    ],
    efforts: EFFORT,
    fast: true,
    defaults: { permission_mode: "auto", effort: "medium" },
  },
  codex: {
    modes: [MODE.plan, MODE.accept_edits, MODE.auto, MODE.bypass_permissions],
    models: [
      { value: "gpt-6.2-sol", label: "GPT-6.2-Sol" },
      { value: "gpt-6.2-astra", label: "GPT-6.2-Astra" },
      { value: "gpt-6.1-terra", label: "GPT-6.1 Terra" },
      { value: "gpt-6-luna", label: "GPT-6-Luna" },
      { value: "gpt-5.5", label: "GPT-5.5" },
    ],
    liveModels: true,
    efforts: EFFORT,
    fast: true,
    defaults: { permission_mode: "auto", effort: "medium" },
  },
  gemini: {
    modes: [MODE.plan, MODE.default, MODE.accept_edits, MODE.bypass_permissions],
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
    modes: [MODE.plan, MODE.default, MODE.bypass_permissions],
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
  const fallback = caps.models.map((m) => ({ id: m.value, label: m.label, efforts: [], description: m.hint }));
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

const CLAUDE_ALIASES: Record<string, string> = {
  opus: "claude-opus-5-5", sonnet: "claude-sonnet-5-5", haiku: "claude-haiku-5-5", fable: "claude-fable-5-2",
};

const key = (threadId: string) => `apex.runOptions.${threadId}`;

/** Descarta o que o agente não suporta e completa o que falta com o padrão do app. */
export function sanitizeRunOptions(agent: AgentKind, saved: RunOptions): RunOptions {
  const caps = AGENT_CAPS[agent];
  const o: RunOptions = { ...caps.defaults, ...saved };
  if (!caps.modes.some((m) => m.value === o.permission_mode)) o.permission_mode = caps.defaults.permission_mode;
  if (!caps.efforts.some((e) => e.value === o.effort)) o.effort = caps.defaults.effort;
  if (!o.effort) delete o.effort;
  if (!o.model) delete o.model;
  if (!caps.fast || !o.fast) delete o.fast;
  // aliases antigos do Claude (salvos antes dos IDs versionados)
  if (agent === "claude" && o.model && CLAUDE_ALIASES[o.model]) o.model = CLAUDE_ALIASES[o.model];
  return o;
}

/** Opções salvas da thread; sem nada salvo, valem os padrões do agente definidos nas Configurações. */
export function loadRunOptions(threadId: string, agent: AgentKind): RunOptions {
  try {
    const raw = localStorage.getItem(key(threadId));
    if (raw) return sanitizeRunOptions(agent, JSON.parse(raw));
  } catch { /* storage indisponível ou corrompido */ }
  return sanitizeRunOptions(agent, getPrefs().agentDefaults[agent] ?? {});
}

/**
 * Troca o modelo. Esforço que o novo modelo não aceita vira medium, ou o mais
 * alto disponível.
 */
export function withModel(agent: AgentKind, value: RunOptions, model: string | null, models: ModelInfo[]): RunOptions {
  const next: RunOptions = { ...value, model: model ?? undefined };
  if (!model) delete next.model;
  const allowed = effortsFor(agent, models.find((m) => m.id === model));
  if (next.effort && allowed.length && !allowed.some((e) => e.value === next.effort)) {
    next.effort = allowed.some((e) => e.value === "medium") ? "medium" : allowed[allowed.length - 1].value;
  }
  return next;
}

export function saveRunOptions(threadId: string, o: RunOptions) {
  try { localStorage.setItem(key(threadId), JSON.stringify(o)); } catch { /* sem storage: só nesta sessão */ }
}
