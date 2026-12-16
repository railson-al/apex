import { Fragment, useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { useAsync } from "../../hooks/useAsync";
import { AGENT_CAPS, sanitizeRunOptions } from "../../lib/agentCaps";
import { formatBytes, readAppMemory } from "../../lib/appMemory";
import { confirmAction } from "../../lib/confirm";
import { DEFAULT_PREFS, PREF_RANGE, resetPrefs, setPrefs, toggleFavorite, usePrefs, type Prefs } from "../../lib/prefs";
import { AGENTS, M, PROTOCOL_VERSION, type AgentKind, type AgentLimits, type AgentStatus, type Settings } from "../../lib/protocol";
import type { SettingsSection } from "../../lib/settingsNav";
import { applyTheme } from "../../lib/theme";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Icon, type IconName } from "../common/Icon";
import { Modal } from "../common/Modal";
import { UpdateList, useAgentUpdates } from "../footer/agentUpdates";
import { PipelineSettingsForm } from "../tasks/PipelineSettings";
import { RunOptionsPicker } from "../threads/RunOptionsBar";
import { Group, NumberRow, Row, SelectRow, SwitchRow } from "./controls";
import { settingsError, useSettings, type SaveState } from "./useSettings";
import "../tasks/tasks.css";
import "./settings.css";

const SECTIONS: { id: SettingsSection; label: string; icon: IconName; hint: string; group: string }[] = [
  { group: "Preferências", id: "general", label: "Geral", icon: "settings", hint: "Como o Apex abre, cria threads e envia mensagens." },
  { group: "Preferências", id: "appearance", label: "Aparência", icon: "palette", hint: "Tema, tamanho do texto e movimento." },
  { group: "Preferências", id: "editor", label: "Editor e terminal", icon: "code", hint: "Leitura e edição de código." },
  { group: "Preferências", id: "shortcuts", label: "Atalhos", icon: "keyboard", hint: "Teclas disponíveis no app." },
  { group: "Agentes", id: "agents", label: "Agentes e modelos", icon: "zap", hint: "Com que modelo, esforço e modo cada agente começa." },
  { group: "Agentes", id: "pipeline", label: "Pipeline de Tasks", icon: "tasks", hint: "Execução automática das tasks, etapa por etapa." },
  { group: "Agentes", id: "subscriptions", label: "Assinaturas e CLIs", icon: "terminal", hint: "O que está instalado e conectado nesta máquina." },
  { group: "Apex", id: "about", label: "Sistema", icon: "info", hint: "Versão, memória e restauração dos padrões." },
];

export function SettingsPage({ section, onSection, onClose }: {
  section: SettingsSection; onSection: (s: SettingsSection) => void; onClose: () => void;
}) {
  const { settings, error, state, update, retry } = useSettings();
  const current = SECTIONS.find((s) => s.id === section)!;
  const invalid = settings ? settingsError(settings) : null;
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => { if (body.current) body.current.scrollTop = 0; }, [section]);

  return (
    <Modal title="Configurações" bare className="settings-page" onClose={onClose}>
      <nav className="set-nav" aria-label="Seções das configurações">
        {SECTIONS.map((s, i) => (
          <Fragment key={s.id}>
            {s.group !== SECTIONS[i - 1]?.group && <span className="set-nav-title">{s.group}</span>}
            <button type="button" aria-current={s.id === section ? "page" : undefined} onClick={() => onSection(s.id)}>
              <Icon name={s.icon} size={18} /><span>{s.label}</span>
            </button>
          </Fragment>
        ))}
      </nav>
      <button type="button" className="ghost icon-btn set-close" aria-label="Fechar configurações" title="Fechar" onClick={onClose}>
        <Icon name="close" size={16} />
      </button>
      <div className="set-body" ref={body}>
        <div className="set-column">
          <header className="set-head">
            <div>
              <h1 className="sr-only">Configurações</h1>
              <h2>{current.label}</h2>
              <p>{current.hint}</p>
            </div>
            <SaveBadge state={invalid ? "idle" : state} />
          </header>
          {error && (
            <div className="error set-error" role="alert">
              <span>{settings ? "Não foi possível salvar" : "Não foi possível carregar"}: {error}</span>
              <button type="button" className="ghost" onClick={retry}>Tentar de novo</button>
            </div>
          )}
          {invalid && <div className="error" role="alert">{invalid} Nada será salvo até corrigir.</div>}
          <Section id={section} settings={settings} update={update} />
        </div>
      </div>
    </Modal>
  );
}

function SaveBadge({ state }: { state: SaveState }) {
  return (
    <span className="set-saved" role="status">
      {state === "saving" && "Salvando…"}
      {state === "saved" && <><Icon name="check" size={13} />Salvo</>}
    </span>
  );
}

interface SectionProps { settings: Settings | null; update: (patch: Partial<Settings>) => void }

function Section({ id, settings, update }: SectionProps & { id: SettingsSection }) {
  switch (id) {
    case "general": return <General settings={settings} update={update} />;
    case "appearance": return <Appearance settings={settings} update={update} />;
    case "agents": return <Agents />;
    case "pipeline": return settings && (
      <>
        <p className="set-group-hint">Valores em branco herdam: task, projeto, configuração global, depois o padrão da CLI.</p>
        <PipelineSettingsForm value={settings.pipeline} defaultAgent={settings.default_agent} onChange={(pipeline) => update({ pipeline })} />
      </>
    );
    case "editor": return <EditorTerminal />;
    case "subscriptions": return <Subscriptions />;
    case "shortcuts": return <Shortcuts />;
    case "about": return <About />;
  }
}

function General({ settings, update }: SectionProps) {
  const prefs = usePrefs();
  return (
    <>
      {settings && (
        <Group title="Projetos e threads">
          <SelectRow
            title="Agente padrão" hint="Usado quando o projeto não define o próprio agente."
            value={settings.default_agent} options={AGENTS.map((a) => ({ value: a, label: AGENT_META[a].name }))}
            onChange={(default_agent) => update({ default_agent })}
          />
          <Row title="Pasta das worktrees" hint="Onde novas worktrees são criadas. Um caminho relativo parte da pasta do projeto.">
            <input
              className="set-path mono" aria-label="Pasta das worktrees" spellCheck={false} value={settings.worktree_root}
              onChange={(e) => update({ worktree_root: e.target.value })}
            />
          </Row>
        </Group>
      )}
      <Group title="Uso do app">
        <SelectRow
          title="Ao abrir, mostrar" value={prefs.startView} onChange={(startView) => setPrefs({ startView })}
          options={[{ value: "last", label: "Última tela usada" }, { value: "home", label: "Início" }, { value: "tasks", label: "Tarefas" }]}
        />
        <SelectRow
          title="Enviar mensagem com" value={prefs.sendKey} onChange={(sendKey) => setPrefs({ sendKey })}
          hint={prefs.sendKey === "enter" ? "Shift+Enter quebra a linha." : "Enter quebra a linha."}
          options={[{ value: "enter", label: "Enter" }, { value: "ctrl-enter", label: "Ctrl+Enter" }]}
        />
      </Group>
    </>
  );
}

function Appearance({ settings, update }: SectionProps) {
  const prefs = usePrefs();
  return (
    <Group>
      {settings && (
        <SelectRow
          title="Tema" value={settings.theme}
          options={[{ value: "system", label: "Acompanhar o sistema" }, { value: "dark", label: "Escuro" }, { value: "light", label: "Claro" }]}
          onChange={(theme) => { applyTheme(theme); update({ theme }); }}
        />
      )}
      <SelectRow<Prefs["textSize"]>
        title="Tamanho do texto" hint="Vale para toda a interface. Editor e terminal têm tamanho próprio."
        value={prefs.textSize} onChange={(textSize) => setPrefs({ textSize })}
        options={[{ value: "small", label: "Pequeno" }, { value: "normal", label: "Normal" }, { value: "large", label: "Grande" }]}
      />
      <SwitchRow
        title="Reduzir movimento" hint="Desliga animações e transições, mesmo que o sistema não peça."
        value={prefs.reduceMotion} onChange={(reduceMotion) => setPrefs({ reduceMotion })}
      />
    </Group>
  );
}

function Agents() {
  const { agentDefaults, favorites } = usePrefs();
  return (
    <>
      <Group title="Padrão de cada agente" hint="Vale para threads em que você ainda não mudou as opções. As tasks usam a configuração da pipeline.">
        {AGENTS.map((a) => {
          const value = sanitizeRunOptions(a, agentDefaults[a] ?? {});
          const { [a]: own, ...others } = agentDefaults;
          const mode = AGENT_CAPS[a].modes.find((m) => m.value === value.permission_mode);
          return (
            <Row key={a} title={<span className="set-agent"><AgentIcon agent={a} size={16} />{AGENT_META[a].name}</span>} hint={mode?.label}>
              {own && <button type="button" className="ghost" onClick={() => setPrefs({ agentDefaults: others })}>Restaurar</button>}
              <RunOptionsPicker
                agent={a} label={`Padrão do ${AGENT_META[a].name}`} value={value}
                onChange={(o) => setPrefs({ agentDefaults: { ...agentDefaults, [a]: o } })}
              />
            </Row>
          );
        })}
      </Group>
      <Group title="Modelos favoritos" hint="Aparecem juntos na primeira aba do seletor. Marque com a estrela ao lado do modelo.">
        {favorites.length === 0 && <p className="set-empty">Nenhum favorito ainda.</p>}
        {favorites.map((f) => (
          <Row key={`${f.agent}:${f.model}`} title={<span className="set-agent"><AgentIcon agent={f.agent} size={16} />{f.label}</span>} hint={f.model}>
            <button type="button" className="ghost" aria-label={`Remover ${f.label} dos favoritos`} onClick={() => toggleFavorite(f)}>Remover</button>
          </Row>
        ))}
      </Group>
    </>
  );
}

function EditorTerminal() {
  const p = usePrefs();
  return (
    <>
      <Group title="Editor">
        <NumberRow title="Tamanho da fonte do editor" unit="px" range={PREF_RANGE.editorFontSize} step={0.5} value={p.editorFontSize} onChange={(editorFontSize) => setPrefs({ editorFontSize })} />
        <SwitchRow title="Quebrar linhas longas" hint="Evita a rolagem horizontal." value={p.editorWrap} onChange={(editorWrap) => setPrefs({ editorWrap })} />
        <SwitchRow title="Números de linha" value={p.editorLineNumbers} onChange={(editorLineNumbers) => setPrefs({ editorLineNumbers })} />
      </Group>
      <Group title="Terminal">
        <NumberRow title="Tamanho da fonte do terminal" unit="px" range={PREF_RANGE.termFontSize} step={0.5} value={p.termFontSize} onChange={(termFontSize) => setPrefs({ termFontSize })} />
        <SwitchRow title="Cursor piscando" value={p.termCursorBlink} onChange={(termCursorBlink) => setPrefs({ termCursorBlink })} />
        <NumberRow title="Histórico do terminal" hint="Quantas linhas ficam disponíveis ao rolar para cima." unit="linhas" range={PREF_RANGE.termScrollback} step={500} value={p.termScrollback} onChange={(termScrollback) => setPrefs({ termScrollback })} />
      </Group>
    </>
  );
}

function Subscriptions() {
  const api = useApi();
  const status = useAsync(() => api.call<AgentStatus[]>(M.AGENT_STATUS), [api]);
  const limits = useAsync(() => api.call<AgentLimits[]>(M.AGENT_LIMITS), [api]);
  const { updates, runs, runUpdate, check } = useAgentUpdates();
  const plan = (a: AgentKind) => limits.data?.find((l) => l.agent === a)?.plan;
  return (
    <>
      <Group title="Assinaturas">
        {status.error && <div className="error" role="alert">{status.error}</div>}
        {!status.data && status.loading && <p className="set-empty">Verificando…</p>}
        {status.data?.map((s) => {
          const [tone, text] = !s.installed ? ["off", "Não instalado"]
            : s.logged_in === false ? ["warn", "Sem login"]
              : s.logged_in === null ? ["on", "Instalado"] : ["on", "Conectado"];
          const name = plan(s.agent);
          return (
            <Row
              key={s.agent} title={<span className="set-agent"><AgentIcon agent={s.agent} size={16} />{AGENT_META[s.agent].name}</span>}
              hint={s.binary_path ?? "CLI não encontrada no PATH"}
            >
              {name && <span className="sub-plan">{name}</span>}
              <span className="set-status"><span className={`dot ${tone}`} />{text}</span>
            </Row>
          );
        })}
      </Group>
      <Group title="Versões das CLIs">
        {updates.error && <div className="error" role="alert">{updates.error}</div>}
        {!updates.data && updates.loading && <p className="set-empty">Verificando…</p>}
        <div className="set-updates"><UpdateList updates={updates.data} runs={runs} onRun={runUpdate} /></div>
      </Group>
      <button type="button" className="frosted set-action" disabled={status.loading || updates.loading} onClick={() => { void status.reload(); void limits.reload(); check(); }}>
        <Icon name="refresh" size={14} />Verificar agora
      </button>
    </>
  );
}

function Shortcuts() {
  const { sendKey } = usePrefs();
  const groups: [string, [string, string][]][] = [
    ["Geral", [["Mostrar ou recolher a barra lateral", "Ctrl+B"], ["Fechar diálogo ou menu", "Esc"]]],
    ["Conversa", [["Enviar mensagem", sendKey === "enter" ? "Enter" : "Ctrl+Enter"], ["Quebrar linha", sendKey === "enter" ? "Shift+Enter" : "Enter"]]],
    ["Seletor de modelo", [["Escolher um dos nove primeiros modelos", "Ctrl+1 … 9"], ["Percorrer a lista", "↑ ↓"], ["Ir para a estrela de favorito", "→"]]],
    ["Editor", [["Salvar arquivo", "Ctrl+S"]]],
  ];
  return groups.map(([title, rows]) => (
    <Group key={title} title={title}>
      {rows.map(([label, keys]) => <Row key={label} title={label}><kbd>{keys}</kbd></Row>)}
    </Group>
  ));
}

function About() {
  const api = useApi();
  const prefs = usePrefs();
  const ping = useAsync(() => api.call<{ protocol: number }>(M.PING), [api]);
  const [version, setVersion] = useState<string | null>(null);
  const [memory, setMemory] = useState<number | null>(null);
  useEffect(() => {
    let alive = true;
    if ("__TAURI_INTERNALS__" in window) {
      import("@tauri-apps/api/app").then(({ getVersion }) => getVersion()).then((v) => { if (alive) setVersion(v); }, () => {});
    }
    readAppMemory().then((b) => { if (alive) setMemory(b); }, () => {});
    return () => { alive = false; };
  }, []);

  const { agentDefaults: _a, favorites: _f, ...own } = prefs;
  const changed = (Object.keys(own) as (keyof typeof own)[]).some((k) => own[k] !== DEFAULT_PREFS[k]);

  async function reset() {
    const ok = await confirmAction({
      title: "Restaurar preferências?", action: "Restaurar",
      body: "Tela inicial, tecla de envio, tamanho do texto, movimento, editor e terminal voltam ao padrão. Tema, agentes, favoritos e pipeline não mudam.",
    });
    if (ok) resetPrefs();
  }

  return (
    <>
      <Group title="Versão">
        <Row title="Apex"><span className="mono muted">{version ?? "indisponível"}</span></Row>
        <Row title="Daemon (apexd)" hint={`O app usa o protocolo ${PROTOCOL_VERSION}.`}>
          <span className="set-status">
            <span className={`dot ${ping.data ? "on" : ping.error ? "warn" : "off"}`} />
            {ping.data ? `Conectado · protocolo ${ping.data.protocol}` : ping.error ? "Sem resposta" : "Verificando…"}
          </span>
        </Row>
        {memory !== null && <Row title="Memória em uso" hint="App, webview e daemon."><span className="mono muted">{formatBytes(memory)}</span></Row>}
      </Group>
      <Group title="Restauração">
        <Row title="Preferências desta máquina" hint="Tela inicial, tecla de envio, texto, movimento, editor e terminal.">
          <button type="button" className="frosted" disabled={!changed} onClick={() => void reset()}>Restaurar padrões</button>
        </Row>
      </Group>
    </>
  );
}
