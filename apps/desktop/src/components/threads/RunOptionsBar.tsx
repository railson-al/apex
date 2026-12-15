import { useEffect, useState } from "react";
import { Menu } from "../common/Menu";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { useApi, type Api } from "../../lib/api";
import { M, type AgentKind, type AgentModels, type Effort, type ModelInfo, type PermissionMode, type RunOptions } from "../../lib/protocol";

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
  // aliases antigos do Claude (salvos antes dos IDs versionados)
  if (agent === "claude" && o.model && CLAUDE_ALIASES[o.model]) o.model = CLAUDE_ALIASES[o.model];
  return o;
}

export function saveRunOptions(threadId: string, o: RunOptions) {
  try { localStorage.setItem(key(threadId), JSON.stringify(o)); } catch { /* sem storage: só nesta sessão */ }
}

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

/** Barrinhas de sinal: quanto mais altas acesas, maior o effort. */
function EffortBars({ effort }: { effort: Effort | undefined }) {
  const level = EFFORT.findIndex((e) => e.value === effort) + 1;
  return (
    <span className="effort-bars" aria-hidden>
      {EFFORT.map((_, i) => <i key={i} className={i < level ? "on" : ""} style={{ height: 4 + i * 2 }} />)}
    </span>
  );
}

const MODE_TONE: Partial<Record<PermissionMode, string>> = { bypass_permissions: "danger", plan: "calm" };

export function RunOptionsBar({ agent, value, onChange, disabled, context }: {
  agent: AgentKind; value: RunOptions; onChange: (o: RunOptions) => void; disabled?: boolean;
  /** Conteúdo extra antes do seletor de modelo (ex.: worktree/branch da thread). */
  context?: React.ReactNode;
}) {
  const caps = AGENT_CAPS[agent];
  const models = useAgentModels(agent);
  const selected = models.find((m) => m.id === value.model);
  const efforts = effortsFor(agent, selected);
  const mode = caps.modes.find((m) => m.value === value.permission_mode) ?? caps.modes[0];
  const agentName = AGENT_META[agent].name;
  const hintOf = (m: Choice<PermissionMode>) => m.hint?.replaceAll("{a}", agentName);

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

  const modelOptions = [
    { value: "", label: "Modelo padrão", hint: "O que a CLI usa por padrão" },
    ...models.map((m) => ({ value: m.id, label: m.label, hint: m.description ?? (m.label !== m.id ? m.id : undefined) })),
    // modelo salvo que a CLI deixou de listar: mantém visível em vez de trocar calado
    ...(value.model && !selected ? [{ value: value.model, label: value.model }] : []),
  ];

  return (
    <div className="run-options" role="group" aria-label="Opções do agente">
      <Menu
        label="Modo de operação"
        className={`mode-menu ${MODE_TONE[mode.value] ?? ""}`}
        title={hintOf(mode)}
        hideTitle
        disabled={disabled}
        value={mode.value}
        options={caps.modes.map((m) => ({ ...m, hint: hintOf(m), tone: MODE_TONE[m.value], icon: <ModeIcon mode={m.value} /> }))}
        onChange={(v) => onChange({ ...value, permission_mode: v as PermissionMode })}
        trigger={<><ModeIcon mode={mode.value} /><span>{mode.label}</span></>}
      />
      <span className="run-options-spacer" />
      {context}
      <Menu
        label="Modelo"
        className="model-menu"
        align="end"
        disabled={disabled}
        value={value.model ?? ""}
        options={modelOptions}
        onChange={(v) => setModel(v || undefined)}
        search={{ placeholder: "Buscar modelos…", onSubmit: caps.freeModel ? (t) => setModel(t) : undefined }}
        trigger={
          <>
            <AgentIcon agent={agent} size={14} />
            <span className="model-name">{selected?.label ?? value.model ?? "Modelo padrão"}</span>
            {efforts.length > 0 && <span className="model-effort">{EFFORT.find((e) => e.value === value.effort)?.label ?? value.effort}</span>}
            {efforts.length > 0 && <EffortBars effort={value.effort} />}
          </>
        }
        footer={efforts.length > 0 ? () => (
          <div className="menu-section">
            <div className="menu-section-title">Esforço</div>
            <div className="segmented" role="radiogroup" aria-label="Esforço">
              {efforts.map((e) => (
                <button
                  key={e.value} type="button" role="radio" aria-checked={e.value === value.effort}
                  onClick={() => onChange({ ...value, effort: e.value })}
                >{e.label}</button>
              ))}
            </div>
          </div>
        ) : undefined}
      />
    </div>
  );
}
