import { useApi } from "../../lib/api";
import { M, type PullRequest } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";

export function PrsPane({ root }: { root: string }) {
  const api = useApi();
  const prs = useAsync(() => api.call<PullRequest[]>(M.GIT_PRS, { root }), [api, root]);
  return (
    <div className="pane">
      <div className="row space"><strong>Pull requests</strong><button className="ghost" onClick={() => prs.reload()} aria-label="Atualizar PRs">↻</button></div>
      {prs.loading && <p className="muted">Carregando…</p>}
      {prs.error && <div className="error">{prs.error}</div>}
      {prs.data?.length === 0 && <p className="muted">Nenhum PR aberto.</p>}
      <ul className="commits">
        {prs.data?.map((p) => (
          <li key={p.number}>
            <strong>#{p.number}</strong> {p.title} {p.is_draft && <span className="badge">rascunho</span>}
            <div className="muted small">{p.author} · {p.head_ref} · {p.state}</div>
          </li>
        ))}
      </ul>
    </div>
  );
}
