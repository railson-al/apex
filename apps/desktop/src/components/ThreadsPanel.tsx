import { useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import { useApi } from "../lib/api";
import { AGENTS, M, type AgentEvent, type AgentKind, type Message, type Thread, type ThreadState } from "../lib/protocol";
import type { Selection } from "../App";
import { useAsync } from "./useAsync";

export function ThreadsPanel({ selection }: { selection: Selection }) {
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

interface LiveItem { kind: "text" | "tool" | "error"; content: string }

export function ChatPanel({ thread }: { thread: Thread }) {
  const api = useApi();
  const msgs = useAsync(() => api.call<Message[]>(M.THREAD_MESSAGES, { id: thread.id }), [api, thread.id]);
  const [live, setLive] = useState<LiveItem[]>([]);
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const bottom = useRef<HTMLDivElement>(null);
  const running = thread.state === "running";

  useEffect(
    () =>
      api.onNotification((n) => {
        if (n.method !== M.EV_THREAD_EVENT || n.params.thread_id !== thread.id) return;
        const ev = n.params.event as AgentEvent;
        if (ev.type === "text") setLive((l) => [...l, { kind: "text", content: ev.text }]);
        else if (ev.type === "tool_use") setLive((l) => [...l, { kind: "tool", content: `${ev.name}: ${ev.input}` }]);
        else if (ev.type === "error") setLive((l) => [...l, { kind: "error", content: ev.message }]);
        else if (ev.type === "done") {
          // só limpa o texto ao vivo depois que o histórico persistido chegou
          void msgs.reload().then(() => setLive([]));
        }
      }),
    [api, thread.id, msgs.reload],
  );

  // Se o daemon cair no meio de um turno, o texto ao vivo não terá "done":
  // descarta-o; o histórico persistido é recarregado na reconexão.
  useEffect(() => api.onConnection((c) => { if (!c.connected) setLive([]); }), [api]);

  useEffect(() => {
    bottom.current?.scrollIntoView?.({ block: "end" });
  }, [msgs.data, live]);

  async function send() {
    const t = text.trim();
    if (!t || running || sending) return;
    setSending(true);
    try {
      const m = await api.call<Message>(M.THREAD_SEND, { id: thread.id, text: t });
      msgs.setData((d) => [...(d ?? []), m]);
      setText("");
    } catch (e) {
      setLive((l) => [...l, { kind: "error", content: String(e) }]);
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="chat">
      <div className="messages" aria-live="polite">
        {msgs.data?.map((m) => <MessageView key={m.id} role={m.role} content={m.content} />)}
        {live.map((l, i) => (
          <MessageView key={`live-${i}`} role={l.kind === "text" ? "assistant" : l.kind === "tool" ? "tool" : "system"} content={l.content} />
        ))}
        {running && <div className="typing">{thread.agent} está trabalhando…</div>}
        <div ref={bottom} />
      </div>
      <div className="composer">
        <textarea
          aria-label="Mensagem"
          placeholder={`Mensagem para ${thread.agent} (Ctrl+Enter para enviar)`}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void send(); }
          }}
        />
        {running ? (
          <button className="danger" onClick={() => api.call(M.THREAD_CANCEL, { id: thread.id })}>Parar</button>
        ) : (
          <button onClick={send} disabled={!text.trim() || sending}>Enviar</button>
        )}
      </div>
    </div>
  );
}

function MessageView({ role, content }: { role: string; content: string }) {
  if (role === "tool") return <div className="msg tool"><code>⚙ {content}</code></div>;
  return (
    <div className={`msg ${role}`}>
      {role === "assistant" ? <ReactMarkdown>{content}</ReactMarkdown> : <p>{content}</p>}
    </div>
  );
}
