import { useApi } from "../../lib/api";
import { M, type PullRequest } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { Icon } from "../common/Icon";
import { PaneHeader } from "./PaneHeader";

export function PrsPane({ root }: { root: string }) {
  const api = useApi();
  const prs = useAsync(() => api.call<PullRequest[]>(M.GIT_PRS, { root }), [api, root]);
  return (
    <div className="pane">
      <PaneHeader
        title="Pull requests"
        subtitle={prs.data ? `${prs.data.length} aberto${prs.data.length === 1 ? "" : "s"}` : undefined}
        actions={<button className="pane-btn" onClick={() => prs.reload()} aria-label="Atualizar PRs" data-tip="Atualizar"><Icon name="refresh" size={15} /></button>}
      />
      {prs.loading && !prs.data && <p className="pane-empty">Carregando…</p>}
      {prs.error && <div className="error" role="alert">{prs.error}</div>}
      {prs.data?.length === 0 && (
        <div className="pane-blank"><Icon name="git-pr" size={22} /><p>Nenhum PR aberto.</p></div>
      )}
      <ul className="pr-list">
        {prs.data?.map((p) => (
          <li key={p.number} className="pr-card">
            <span className={`pr-icon ${p.is_draft ? "draft" : "open"}`}><Icon name="git-pr" size={15} /></span>
            <div className="pr-body">
              <a className="pr-title" href={p.url}>{p.title}</a>
              <span className="pr-meta">
                <span className="muted">#{p.number}</span>
                <span className="chip"><Icon name="git-branch" size={11} />{p.head_ref}</span>
                <span className="muted">{p.author}</span>
                {p.is_draft && <span className="badge">rascunho</span>}
              </span>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
