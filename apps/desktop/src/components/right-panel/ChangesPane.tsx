import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type RepoStatus } from "../../lib/protocol";
import { pressable } from "../../lib/a11y";
import { useAsync } from "../../hooks/useAsync";

export function ChangesPane({ root }: { root: string }) {
  const api = useApi();
  const st = useAsync(() => api.call<RepoStatus>(M.GIT_STATUS, { root }), [api, root]);
  const [file, setFile] = useState<string | null>(null);
  const diff = useAsync(() => (file ? api.call<string>(M.GIT_DIFF, { root, file }) : Promise.resolve("")), [api, root, file]);
  // atualiza quando um agente termina um turno
  useEffect(() => api.onNotification((n) => { if (n.method === M.EV_THREAD_STATE && n.params.state !== "running") void st.reload(); }), [api, st.reload]);
  const s = st.data;
  return (
    <div className="pane">
      <div className="row space">
        <strong>⎇ {s?.branch ?? "…"}</strong>
        <span className="muted small">{s?.upstream ? `${s.upstream} ↑${s.ahead} ↓${s.behind}` : "sem upstream"}</span>
        <button className="ghost" onClick={() => st.reload()} aria-label="Atualizar status">↻</button>
      </div>
      {st.error && <div className="error">{st.error}</div>}
      {s && s.changes.length === 0 && <p className="muted">Sem alterações.</p>}
      <ul className="changes">
        {s?.changes.map((c) => (
          <li key={c.path} className={file === c.path ? "active" : ""} {...pressable(() => setFile(c.path))}>
            <code className="code">{c.code}</code> {c.path}
          </li>
        ))}
      </ul>
      {file && <pre className="diff">{diff.data?.split("\n").map((l, i) => (
        <div key={i} className={l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : l.startsWith("@@") ? "hunk" : ""}>{l || " "}</div>
      ))}</pre>}
    </div>
  );
}
