import { forwardRef, memo, useEffect, useImperativeHandle, useRef, useState, type ReactNode, type UIEvent } from "react";
import { Markdown } from "./Markdown";
import { useApi } from "../../lib/api";
import { M, type AgentEvent, type AgentKind, type Message } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";

interface LiveItem { kind: "text" | "tool" | "error"; content: string }

export interface ThreadLogHandle {
  /** Acrescenta uma mensagem ao histórico já carregado (ex.: a que o usuário acabou de enviar). */
  append: (m: Message) => void;
  /** Vai para o fim da conversa e volta a acompanhá-la. */
  jump: () => void;
}

/**
 * Log de uma thread: histórico (`thread.messages`) + streaming ao vivo
 * (`thread.event`). Não tem compositor: quem precisa de envio o monta ao redor.
 */
export const ThreadLog = forwardRef<ThreadLogHandle, {
  threadId: string;
  agent: AgentKind;
  /** Turno em andamento: mostra o indicador de trabalho. */
  running: boolean;
  /** Conteúdo exibido quando não há mensagens (só depois do histórico carregar). */
  empty?: ReactNode;
  /** Classe extra no contêiner (ex.: altura limitada no detalhe da task). */
  className?: string;
  /** Há mensagens novas abaixo do ponto que o usuário está lendo? */
  onUnread?: (unread: boolean) => void;
}>(function ThreadLog({ threadId, agent, running, empty, className, onUnread }, ref) {
  const api = useApi();
  const msgs = useAsync(() => api.call<Message[]>(M.THREAD_MESSAGES, { id: threadId }), [api, threadId]);
  const [live, setLive] = useState<LiveItem[]>([]);
  const bottom = useRef<HTMLDivElement>(null);

  // acompanha o fim da conversa só se o usuário já estiver nele
  const stick = useRef(true);
  const jump = () => {
    stick.current = true;
    onUnread?.(false);
    bottom.current?.scrollIntoView?.({ block: "end" });
  };
  const onScroll = (e: UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    if (stick.current) onUnread?.(false);
  };

  useImperativeHandle(ref, () => ({
    append: (m: Message) => { stick.current = true; msgs.setData((d) => [...(d ?? []), m]); },
    jump,
  }));

  useEffect(
    () =>
      api.onNotification((n) => {
        if (n.method !== M.EV_THREAD_EVENT || n.params.thread_id !== threadId) return;
        const ev = n.params.event as AgentEvent;
        if (ev.type === "text") setLive((l) => [...l, { kind: "text", content: ev.text }]);
        else if (ev.type === "tool_use") setLive((l) => [...l, { kind: "tool", content: `${ev.name}: ${ev.input}` }]);
        else if (ev.type === "error") setLive((l) => [...l, { kind: "error", content: ev.message }]);
        else if (ev.type === "done") {
          // só limpa o texto ao vivo depois que o histórico persistido chegou
          void msgs.reload().then(() => setLive([]));
        }
      }),
    [api, threadId, msgs.reload],
  );

  // Se o daemon cair no meio de um turno, o texto ao vivo não terá "done":
  // descarta-o; o histórico persistido é recarregado na reconexão.
  useEffect(() => api.onConnection((c) => { if (!c.connected) setLive([]); }), [api]);

  useEffect(() => {
    if (stick.current) jump();
    else if (live.length) onUnread?.(true);
  }, [msgs.data, live]);

  const items = [
    ...(msgs.data ?? []).map((m) => ({ role: m.role, content: m.content })),
    ...live.map((l) => ({ role: l.kind === "text" ? "assistant" : l.kind === "tool" ? "tool" : "system", content: l.content })),
  ];

  return (
    <div className={`messages ${className ?? ""}`.trim()} aria-live="polite" onScroll={onScroll}>
      <div className="chat-column">
        {msgs.data && !items.length && !running && empty}
        {groupTools(items).map((g, i) =>
          Array.isArray(g)
            ? <ToolGroup key={i} items={g} />
            : <MessageView key={i} role={g.role} content={g.content} />,
        )}
        {running && (
          <div className="typing">
            <span className="typing-mark"><AgentIcon agent={agent} size={14} /></span>
            {AGENT_META[agent].name} está trabalhando<span className="dots" aria-hidden><i /><i /><i /></span>
          </div>
        )}
        <div ref={bottom} />
      </div>
    </div>
  );
});

interface Item { role: string; content: string }

/** Agrupa chamadas de ferramenta consecutivas num bloco recolhível. */
export function groupTools(items: Item[]): (Item | Item[])[] {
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
