import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { AGENTS, M, type AgentKind, type Thread, type ThreadState } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { useAsync } from "../../hooks/useAsync";
import { ChatPanel } from "./ChatPanel";

export function ThreadsPanel({ selection, focus }: { selection: Selection; focus?: { id: string } | null }) {
  const api = useApi();
  const threads = useAsync(
    () => api.call<Thread[]>(M.THREAD_LIST, { project_id: selection.project.id, worktree_path: selection.worktree }),
    [api, selection.project.id, selection.worktree],
  );
  const [activeId, setActiveId] = useState<string | null>(null);
  const [agent, setAgent] = useState<AgentKind | "">("");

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

  async function create() {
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
    if (!confirm(`Apagar a thread "${t.title}"?`)) return;
    try {
      await api.call(M.THREAD_DELETE, { id: t.id });
      if (activeId === t.id) setActiveId(null);
      await threads.reload();
    } catch (e) {
      setErr(String(e));
    }
  }

  const active = threads.data?.find((t) => t.id === activeId) ?? null;

  return (
    <div className="threads">
      <div className="thread-tabs" role="tablist">
        {threads.data?.map((t) => (
          <div key={t.id} className={`thread-tab ${t.id === activeId ? "active" : ""}`}>
            <button role="tab" aria-selected={t.id === activeId} className="tab-select" onClick={() => setActiveId(t.id)}>
            <span className={`dot ${t.state === "running" ? "busy" : t.state === "error" ? "warn" : "on"}`} />
            <span className="agent-badge">{t.agent}</span>
            <span className="label">{t.title}</span>
            </button>
            <button className="ghost" onClick={() => void remove(t)} aria-label={`Apagar thread ${t.title}`}>×</button>
          </div>
        ))}
        <div className="new-thread">
          <select aria-label="Agente da nova thread" value={agent} onChange={(e) => setAgent(e.target.value as AgentKind)}>
            <option value="">padrão</option>
            {AGENTS.map((a) => <option key={a}>{a}</option>)}
          </select>
          <button className="frosted" onClick={create}>+ Thread</button>
        </div>
      </div>
      {(err || threads.error) && <div className="error">{err ?? threads.error}</div>}
      {active ? <ChatPanel key={active.id} thread={active} /> : <div className="empty"><p>Crie uma thread para conversar com um agente nesta worktree.</p></div>}
    </div>
  );
}
