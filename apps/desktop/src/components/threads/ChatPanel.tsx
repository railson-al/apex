import { useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Message, type Thread, type Worktree } from "../../lib/protocol";
import { loadRunOptions, saveRunOptions } from "../../lib/agentCaps";
import { usePrefs } from "../../lib/prefs";
import { RunOptionsBar } from "./RunOptionsBar";
import { ThreadLog, type ThreadLogHandle } from "./ThreadLog";
import { useAsync } from "../../hooks/useAsync";
import { setViewing } from "../../lib/activity";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";

export function ChatPanel({ thread }: { thread: Thread }) {
  const log = useRef<ThreadLogHandle>(null);
  const [sendError, setSendError] = useState<string | null>(null);
  const [unread, setUnread] = useState(false);
  const running = thread.state === "running";
  const { sendKey } = usePrefs();

  // thread visível: status "concluído"/"precisa de resposta" conta como visto
  useEffect(() => {
    setViewing(thread.id);
    return () => setViewing(null);
  }, [thread.id, thread.state]);

  return (
    <div className="chat">
      <ThreadLog
        ref={log}
        threadId={thread.id}
        agent={thread.agent}
        running={running}
        onUnread={setUnread}
        empty={
          <div className="chat-empty">
            <span className="chat-empty-mark"><AgentIcon agent={thread.agent} size={28} /></span>
            <h2>{thread.title}</h2>
            <p>Converse com o {AGENT_META[thread.agent].name}. {sendKey === "enter" ? "Enter envia, Shift+Enter quebra a linha." : "Ctrl+Enter envia, Enter quebra a linha."}</p>
          </div>
        }
      />
      {sendError && <div className="chat-send-error msg system">{sendError}</div>}
      <Composer
        thread={thread} unread={unread} onJump={() => log.current?.jump()}
        onSend={() => setSendError(null)}
        onSent={(m) => log.current?.append(m)}
        onError={setSendError}
      />
    </div>
  );
}

/** Campo de mensagem. O rascunho vive aqui para digitar não re-renderizar a conversa. */
function Composer({ thread, unread, onJump, onSend, onSent, onError }: {
  thread: Thread; unread: boolean; onJump: () => void; onSend: () => void; onSent: (m: Message) => void; onError: (e: string) => void;
}) {
  const api = useApi();
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [opts, setOpts] = useState(() => loadRunOptions(thread.id, thread.agent));
  const { agentDefaults, sendKey } = usePrefs();
  useEffect(() => setOpts(loadRunOptions(thread.id, thread.agent)), [thread.id, thread.agent, agentDefaults]);
  const running = thread.state === "running";

  async function send() {
    const t = text.trim();
    if (!t || running || sending) return;
    setSending(true);
    onSend();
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
            if (e.key === "Enter" && !e.shiftKey && (sendKey === "enter" || e.ctrlKey || e.metaKey)) { e.preventDefault(); void send(); }
          }}
        />
        {running ? (
          <button className="send-btn stop" title="Parar" onClick={() => api.call(M.THREAD_CANCEL, { id: thread.id })}>
            <svg width="12" height="12" viewBox="0 0 24 24" aria-hidden><rect x="5" y="5" width="14" height="14" rx="2.5" fill="currentColor" /></svg><span className="sr-only">Parar</span>
          </button>
        ) : (
          <button className="send-btn" title={sendKey === "enter" ? "Enviar (Enter)" : "Enviar (Ctrl+Enter)"} onClick={send} disabled={!text.trim() || sending}>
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
