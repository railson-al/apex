import { useEffect, useLayoutEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useApi } from "../../lib/api";
import { Icon } from "../common/Icon";
import { AGENTS, M, type AgentKind, type Thread, type ThreadState } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { confirmAction } from "../../lib/confirm";
import { useAsync } from "../../hooks/useAsync";
import { ChatPanel } from "./ChatPanel";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Menu } from "../common/Menu";
import { TABS_SLOT_ID } from "../common/TitleBar";
import { ProjectIcon } from "../sidebar/ProjectIcon";

/** O estado não tem ícone próprio na aba: vai no nome acessível e na dica. */
const STATE_NOTE: Record<ThreadState, string> = { idle: "", running: ", trabalhando", error: ", com erro" };

export function ThreadsPanel({ selection, focus }: { selection: Selection; focus?: { id: string } | null }) {
  const api = useApi();
  const threads = useAsync(
    () => api.call<Thread[]>(M.THREAD_LIST, { project_id: selection.project.id, worktree_path: selection.worktree }),
    [api, selection.project.id, selection.worktree],
  );
  const [activeId, setActiveId] = useState<string | null>(null);
  const preset = selection.project.default_agent;

  useEffect(() => {
    if (!activeId && threads.data?.length) setActiveId(threads.data[0].id);
  }, [threads.data, activeId]);

  // abre a thread pedida de fora (diálogo "Nova thread")
  useEffect(() => {
    if (!focus) return;
    setActiveId(focus.id);
    if (!threads.data?.some((t) => t.id === focus.id)) void threads.reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus]);

  // estado das threads em tempo real
  useEffect(
    () =>
      api.onNotification((n) => {
        if (n.method === M.EV_THREAD_STATE) {
          threads.setData((ts) => ts?.map((t) => (t.id === n.params.thread_id ? { ...t, state: n.params.state as ThreadState } : t)) ?? ts);
          if (n.params.state !== "running") void threads.reload();
        }
      }),
    [api, threads.setData, threads.reload],
  );

  const [err, setErr] = useState<string | null>(null);

  async function create(agent: AgentKind | "") {
    try {
      const t = await api.call<Thread>(M.THREAD_CREATE, {
        project_id: selection.project.id,
        worktree_path: selection.worktree,
        ...(agent ? { agent } : {}),
      });
      await threads.reload();
      setActiveId(t.id);
      setErr(null);
    } catch (e) {
      setErr(String(e));
    }
  }

  async function remove(t: Thread) {
    if (!(await confirmAction({ title: "Apagar thread?", body: `A conversa "${t.title}" será apagada. Não dá para desfazer.`, action: "Apagar" }))) return;
    try {
      await api.call(M.THREAD_DELETE, { id: t.id });
      if (activeId === t.id) setActiveId(null);
      await threads.reload();
    } catch (e) {
      setErr(String(e));
    }
  }

  const active = threads.data?.find((t) => t.id === activeId) ?? null;

  // as abas moram na faixa do topo da janela; sem ela (painel usado sozinho), ficam aqui mesmo
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => setSlot(document.getElementById(TABS_SLOT_ID)), []);

  const tabs = (
      <div className="thread-tabs" data-tauri-drag-region>
        <div className="thread-tabs-scroll" role="group" aria-label="Threads">
        {threads.data?.map((t) => (
          <div key={t.id} className={`win-tab ${t.id === activeId ? "active" : ""} ${t.state === "running" ? "is-running" : ""}`}>
            <button aria-current={t.id === activeId || undefined} className="tab-select" title={`${AGENT_META[t.agent].name}${STATE_NOTE[t.state]}`} onClick={() => setActiveId(t.id)}>
              <span className="agent-badge"><AgentIcon agent={t.agent} size={16} /><span className="sr-only">{AGENT_META[t.agent].name}{STATE_NOTE[t.state]}</span></span>
              <span className="label">{t.title}</span>
            </button>
            <button className="ghost tab-close" onClick={() => void remove(t)} aria-label={`Apagar thread ${t.title}`}><Icon name="close" size={12} /></button>
          </div>
        ))}
        </div>
        <div className="new-thread">
          <Menu
            action
            label="Nova thread"
            title="Nova thread"
            side="down"
            value={undefined}
            onChange={(v) => void create(v as AgentKind | "")}
            options={[
              { value: "", label: "Padrão do projeto", hint: preset ? AGENT_META[preset].name : "Agente padrão do app", icon: preset ? <AgentIcon agent={preset} size={16} /> : <Icon name="folder" size={16} /> },
              ...AGENTS.map((a) => ({ value: a, label: AGENT_META[a].name, icon: <AgentIcon agent={a} size={16} /> })),
            ]}
            trigger={<Icon name="plus" size={16} />}
          />
        </div>
      </div>
  );

  const { project, worktree } = selection;
  const folder = worktree === project.path ? "principal" : worktree.split(/[\\/]/).filter(Boolean).pop();
  return (
    <div className="threads">
      {slot ? createPortal(tabs, slot) : tabs}
      <div className="topbar" title={worktree}>
        <span className="crumb"><ProjectIcon project={project} size={18} /><span>{project.name}</span></span>
        <span className="crumb-sep" aria-hidden>/</span>
        <span className="crumb"><span>{folder}</span></span>
      </div>
      {(err || threads.error) && <div className="error" role="alert">{err ?? threads.error}</div>}
      {active ? <ChatPanel key={active.id} thread={active} /> : <div className="empty"><p>Clique em + para conversar com um agente nesta worktree.</p></div>}
    </div>
  );
}
