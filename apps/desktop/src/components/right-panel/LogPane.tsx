import { useApi } from "../../lib/api";
import { M, type Commit } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";

export function LogPane({ root }: { root: string }) {
  const api = useApi();
  const log = useAsync(() => api.call<Commit[]>(M.GIT_LOG, { root, limit: 100 }), [api, root]);
  return (
    <div className="pane">
      {log.error && <div className="error">{log.error}</div>}
      <ul className="commits">
        {log.data?.map((c) => (
          <li key={c.hash}><code>{c.hash}</code> {c.subject}<div className="muted small">{c.author} · {new Date(c.date).toLocaleString("pt-BR")}</div></li>
        ))}
      </ul>
    </div>
  );
}
