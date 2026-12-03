import { useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import { useApi } from "../../lib/api";
import { M, type AgentEvent, type Message, type Thread } from "../../lib/protocol";
import { RunOptionsBar, loadRunOptions, saveRunOptions } from "./RunOptionsBar";
import { useAsync } from "../../hooks/useAsync";
import { setViewing } from "../../lib/activity";

interface LiveItem { kind: "text" | "tool" | "error"; content: string }

export function ChatPanel({ thread }: { thread: Thread }) {
  const api = useApi();
  const msgs = useAsync(() => api.call<Message[]>(M.THREAD_MESSAGES, { id: thread.id }), [api, thread.id]);
  const [live, setLive] = useState<LiveItem[]>([]);
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [opts, setOpts] = useState(() => loadRunOptions(thread.id, thread.agent));
  useEffect(() => setOpts(loadRunOptions(thread.id, thread.agent)), [thread.id, thread.agent]);
  const bottom = useRef<HTMLDivElement>(null);
  const running = thread.state === "running";

  // thread visível: status "concluído"/"precisa de resposta" conta como visto
  useEffect(() => {
    setViewing(thread.id);
    return () => setViewing(null);
  }, [thread.id, thread.state]);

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
      const m = await api.call<Message>(M.THREAD_SEND, { id: thread.id, text: t, options: opts });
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
      <RunOptionsBar
        agent={thread.agent}
        value={opts}
        disabled={running}
        onChange={(o) => { setOpts(o); saveRunOptions(thread.id, o); }}
      />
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
