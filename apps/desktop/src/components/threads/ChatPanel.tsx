import { memo, useEffect, useRef, useState } from "react";
import { Markdown } from "./Markdown";
import { useApi } from "../../lib/api";
import { M, type AgentEvent, type Message, type Thread, type Worktree } from "../../lib/protocol";
import { RunOptionsBar, loadRunOptions, saveRunOptions } from "./RunOptionsBar";
import { useAsync } from "../../hooks/useAsync";
import { setViewing } from "../../lib/activity";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";

interface LiveItem { kind: "text" | "tool" | "error"; content: string }

export function ChatPanel({ thread }: { thread: Thread }) {
  const api = useApi();
  const msgs = useAsync(() => api.call<Message[]>(M.THREAD_MESSAGES, { id: thread.id }), [api, thread.id]);
  const [live, setLive] = useState<LiveItem[]>([]);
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

  // acompanha o fim da conversa só se o usuário já estiver nele
  const stick = useRef(true);
  const [unread, setUnread] = useState(false);
  const jump = () => {
    stick.current = true;
    setUnread(false);
    bottom.current?.scrollIntoView?.({ block: "end" });
  };
  const onScroll = (e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    if (stick.current) setUnread(false);
  };
  useEffect(() => {
    if (stick.current) jump();
    else if (live.length) setUnread(true);
  }, [msgs.data, live]);

  const items = [
    ...(msgs.data ?? []).map((m) => ({ role: m.role, content: m.content })),
    ...live.map((l) => ({ role: l.kind === "text" ? "assistant" : l.kind === "tool" ? "tool" : "system", content: l.content })),
  ];

  return (
    <div className="chat">
      <div className="messages" aria-live="polite" onScroll={onScroll}>
        <div className="chat-column">
          {msgs.data && !items.length && !running && (
            <div className="chat-empty">
              <span className="chat-empty-mark"><AgentIcon agent={thread.agent} size={28} /></span>
              <h2>{thread.title}</h2>
              <p>Converse com o {AGENT_META[thread.agent].name}. Enter envia, Shift+Enter quebra a linha.</p>
            </div>
          )}
          {groupTools(items).map((g, i) =>
            Array.isArray(g)
              ? <ToolGroup key={i} items={g} />
              : <MessageView key={i} role={g.role} content={g.content} />,
          )}
          {running && <div className="typing"><span className="typing-mark"><AgentIcon agent={thread.agent} size={14} /></span>{AGENT_META[thread.agent].name} está trabalhando<span className="dots" aria-hidden><i /><i /><i /></span></div>}
          <div ref={bottom} />
        </div>
      </div>
      <Composer
        thread={thread} unread={unread} onJump={jump}
        onSent={(m) => { stick.current = true; msgs.setData((d) => [...(d ?? []), m]); }}
        onError={(e) => setLive((l) => [...l, { kind: "error", content: e }])}
      />
    </div>
  );
}

/** Campo de mensagem. O rascunho vive aqui para digitar não re-renderizar a conversa. */
function Composer({ thread, unread, onJump, onSent, onError }: {
  thread: Thread; unread: boolean; onJump: () => void; onSent: (m: Message) => void; onError: (e: string) => void;
}) {
  const api = useApi();
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [opts, setOpts] = useState(() => loadRunOptions(thread.id, thread.agent));
  useEffect(() => setOpts(loadRunOptions(thread.id, thread.agent)), [thread.id, thread.agent]);
  const running = thread.state === "running";

  async function send() {
    const t = text.trim();
    if (!t || running || sending) return;
    setSending(true);
    try {
      const m = await api.call<Message>(M.THREAD_SEND, { id: thread.id, text: t, options: opts });
      onSent(m);
      setText("");
    } catch (e) {
      onError(String(e));
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="composer-wrap">
      {unread && <button type="button" className="frosted jump-btn" onClick={onJump}>Novas mensagens ↓</button>}
      <div className="composer">
        <textarea
          aria-label="Mensagem"
          rows={1}
          placeholder={`Pergunte ao ${AGENT_META[thread.agent].name} ou peça uma mudança…`}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); }
          }}
        />
        {running ? (
          <button className="send-btn stop" title="Parar" onClick={() => api.call(M.THREAD_CANCEL, { id: thread.id })}>
            <svg width="12" height="12" viewBox="0 0 24 24" aria-hidden><rect x="5" y="5" width="14" height="14" rx="2.5" fill="currentColor" /></svg><span className="sr-only">Parar</span>
          </button>
        ) : (
          <button className="send-btn" title="Enviar (Enter)" onClick={send} disabled={!text.trim() || sending}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.4} strokeLinecap="round" strokeLinejoin="round" aria-hidden><path d="M12 19V5M6 11l6-6 6 6" /></svg><span className="sr-only">Enviar</span>
          </button>
        )}
        <RunOptionsBar
          agent={thread.agent}
          value={opts}
          disabled={running}
          onChange={(o) => { setOpts(o); saveRunOptions(thread.id, o); }}
          context={<WorkspaceChip thread={thread} />}
        />
      </div>
    </div>
  );
}

/**
 * Onde a thread roda: nome da worktree (fora da principal; tooltip com o
 * caminho completo) + branch. Recarrega quando o turno termina — o agente
 * pode ter trocado de branch.
 */
export function WorkspaceChip({ thread }: { thread: Thread }) {
  const api = useApi();
  const wts = useAsync(
    () => api.call<Worktree[]>(M.WORKTREE_LIST, { project_id: thread.project_id }),
    [api, thread.project_id, thread.state],
  );
  const wt = wts.data?.find((w) => samePath(w.path, thread.worktree_path));
  if (!wt) return null;
  const branch = wt.branch ?? (wt.head ? wt.head.slice(0, 7) : "HEAD destacado");
  const name = thread.worktree_path.replace(/[\\/]+$/, "").split(/[\\/]/).pop();
  return (
    <span className="ws-chip">
      {!wt.is_main && (
        <span className="ws-tag tip-up" tabIndex={0} aria-label={`Worktree ${name}: ${thread.worktree_path}`} data-tip={thread.worktree_path}>
          <Icon name="branch" size={12} /><span className="ws-tag-name">{name}</span>
        </span>
      )}
      <span
        className="ws-branch tip-up" tabIndex={0} aria-label={wt.branch ? `Branch ${wt.branch}` : `HEAD destacado em ${branch}`}
        data-tip={wt.branch ? `Branch ${wt.branch}` : `HEAD destacado em ${branch}`}
      >
        <Icon name="git-branch" size={12} /><span className="ws-branch-name">{branch}</span>
      </span>
    </span>
  );
}

const samePath = (a: string, b: string) => a.replace(/[\\/]+$/, "") === b.replace(/[\\/]+$/, "");

interface Item { role: string; content: string }

/** Agrupa chamadas de ferramenta consecutivas num bloco recolhível. */
function groupTools(items: Item[]): (Item | Item[])[] {
  const out: (Item | Item[])[] = [];
  for (const it of items) {
    const last = out[out.length - 1];
    if (it.role === "tool") Array.isArray(last) ? last.push(it) : out.push([it]);
    else out.push(it);
  }
  return out;
}

function ToolGroup({ items }: { items: Item[] }) {
  return (
    <details className="tool-group">
      <summary>
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round" aria-hidden><path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L4 17l3 3 5.3-5.3a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.4-.6-.6-2.4z" /></svg>
        {items.length === 1 ? "1 ação" : `${items.length} ações`}
      </summary>
      {items.map((t, i) => <div key={i} className="msg tool"><code>{t.content}</code></div>)}
    </details>
  );
}

const MessageView = memo(function MessageView({ role, content }: { role: string; content: string }) {
  return (
    <div className={`msg ${role}`}>
      {role === "assistant" ? <Markdown>{content}</Markdown> : <p>{content}</p>}
    </div>
  );
});
