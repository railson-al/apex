import { useState } from "react";
import ReactMarkdown from "react-markdown";
import { useApi } from "../../lib/api";
import { M, type PrDetail, type Task } from "../../lib/protocol";
import { openExternalUrl } from "../../lib/openExternalUrl";
import { useAsync } from "../../hooks/useAsync";
import { Modal } from "../common/Modal";
import { Icon } from "../common/Icon";

/** Os mesmos acessos no card e no detalhe da task, sem navegar para a Home. */
export function TaskPrActions({ task }: { task: Task }) {
  const api = useApi();
  const [viewing, setViewing] = useState(false);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function openBrowser() {
    setOpening(true);
    setError(null);
    try {
      const url = task.pr_url ?? (await api.call<PrDetail>(M.TASK_PR, { id: task.id })).url;
      await openExternalUrl(url);
    } catch (e) { setError(String(e)); }
    finally { setOpening(false); }
  }

  return (
    <div className="task-pr-actions" onClick={(e) => e.stopPropagation()} onDragStart={(e) => e.stopPropagation()}>
      {!task.pr_url && <span className="muted small">{task.status === "running" ? "Publicando PR…" : "Aguardando publicação do PR"}</span>}
      <div className="task-pr-buttons">
        <button type="button" className="frosted small-btn" onClick={() => setViewing(true)}>
          <Icon name="git-pr" size={13} /> Ver PR no app
        </button>
        <button type="button" className="ghost small-btn" disabled={opening} onClick={() => void openBrowser()}>
          {opening ? "Abrindo…" : "Abrir PR no navegador"}
        </button>
      </div>
      {error && <div className="error small" role="alert">{error}</div>}
      {viewing && <TaskPrDialog task={task} onClose={() => setViewing(false)} />}
    </div>
  );
}

function TaskPrDialog({ task, onClose }: { task: Task; onClose: () => void }) {
  const api = useApi();
  const detail = useAsync(() => api.call<PrDetail>(M.TASK_PR, { id: task.id }), [api, task.id]);
  const [tab, setTab] = useState<"overview" | "diff">("overview");
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState<string | null>(null);
  const pr = detail.data;
  const number = pr?.number ?? task.pr_number;
  const canReview = !!pr && pr.state === "OPEN" && !pr.is_draft && !busy && !detail.loading;

  async function review(event: "approve" | "request_changes") {
    setBusy(true); setError(null); setSent(null);
    try {
      await api.call(M.TASK_PR_REVIEW, { id: task.id, event, body: body.trim() });
      setSent(event === "approve" ? "Aprovação enviada ao GitHub." : "Alterações solicitadas no GitHub.");
      setBody("");
      await detail.reload();
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }

  async function external(url: string) {
    try { await openExternalUrl(url); }
    catch (e) { setError(String(e)); }
  }

  return (
    <Modal title={number ? `Pull Request #${number}` : "Pull Request"} onClose={onClose} wide className="task-pr-modal">
      <header className="task-pr-header">
        <div>
          <h4>{pr?.title ?? task.title}</h4>
          {pr && <p className="muted small">{pr.author} · {pr.head_ref} → {pr.base_ref} · {pr.state}{pr.is_draft ? " · Rascunho" : ""}</p>}
        </div>
        <button type="button" className="ghost small-btn" onClick={() => void detail.reload()} disabled={busy || detail.loading}>Atualizar PR</button>
        {(pr?.url || task.pr_url) && <button type="button" className="frosted small-btn" onClick={() => void external((pr?.url ?? task.pr_url)!)}>Abrir PR no navegador</button>}
      </header>
      {detail.error && <div className="error" role="alert">{detail.error}</div>}
      {error && <div className="error" role="alert">{error}</div>}
      {sent && <p role="status">{sent}</p>}
      {detail.loading && !pr && <p className="muted">Carregando PR…</p>}
      {pr && <>
        <nav className="task-tabs" role="tablist" aria-label="Conteúdo do pull request">
          <button type="button" role="tab" aria-selected={tab === "overview"} className={`task-tab ${tab === "overview" ? "is-active" : ""}`} onClick={() => setTab("overview")}>Visão geral</button>
          <button type="button" role="tab" aria-selected={tab === "diff"} className={`task-tab ${tab === "diff" ? "is-active" : ""}`} onClick={() => setTab("diff")}>Alterações</button>
        </nav>
        <div className="task-pr-content" role="tabpanel">
          {tab === "overview" ? <>
            <div className="msg assistant task-markdown"><ReactMarkdown components={{
              a: ({ href, children }) => <a href={href} onClick={(e) => {
                e.preventDefault();
                if (href) void external(new URL(href, pr.url).href);
              }}>{children}</a>,
            }}>{pr.body || "Sem descrição."}</ReactMarkdown></div>
            <h4>Checks e revisão</h4>
            <p className="muted small">{pr.mergeable} · {pr.review_decision || "Sem decisão de revisão"}</p>
            {!pr.checks.length && <p className="muted small">Nenhum check informado.</p>}
            <ul className="task-pr-checks">{pr.checks.map((c, i) => <li key={i}>
              <span>{c.name}</span><span>{c.conclusion || c.status}</span>
              {c.url && <button type="button" className="ghost small-btn" onClick={() => void external(c.url)}>Ver check no navegador</button>}
            </li>)}</ul>
          </> : <pre className="task-pr-diff"><code>{pr.diff || "Nenhuma alteração no diff."}</code></pre>}
        </div>
        {pr.state === "OPEN" && <footer className="task-pr-review">
          <label>Comentário da revisão
            <textarea aria-label="Comentário da revisão" value={body} onChange={(e) => setBody(e.target.value)} rows={3} disabled={busy} placeholder="Obrigatório para solicitar alterações." />
          </label>
          <div className="task-pr-buttons">
            <button type="button" onClick={() => void review("approve")} disabled={!canReview}>{busy ? "Enviando…" : "Aprovar PR"}</button>
            <button type="button" className="frosted" onClick={() => void review("request_changes")} disabled={!canReview || !body.trim()}>Solicitar alterações no PR</button>
          </div>
          {pr.is_draft && <p className="muted small">O PR está em rascunho.</p>}
        </footer>}
      </>}
      <div className="row end"><button type="button" className="ghost" onClick={onClose}>Fechar</button></div>
    </Modal>
  );
}
