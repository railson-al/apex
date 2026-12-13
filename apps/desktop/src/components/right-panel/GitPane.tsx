import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Commit, type FileChange, type RepoStatus } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { Icon } from "../common/Icon";
import { PaneHeader } from "./PaneHeader";

type Sel = { path: string; staged: boolean } | null;

/** Letra e tom de um código do `git status --porcelain` (lado X ou Y). */
function badge(ch: string): { letter: string; tone: string } {
  switch (ch) {
    case "M": return { letter: "M", tone: "mod" };
    case "A": return { letter: "A", tone: "add" };
    case "D": return { letter: "D", tone: "del" };
    case "R": return { letter: "R", tone: "mod" };
    case "C": return { letter: "C", tone: "add" };
    case "U": return { letter: "U", tone: "del" };
    case "?": return { letter: "U", tone: "new" };
    default: return { letter: ch.trim() || "·", tone: "mod" };
  }
}

export function splitChanges(changes: FileChange[]) {
  const staged: FileChange[] = [];
  const unstaged: FileChange[] = [];
  for (const c of changes) {
    const [x, y] = [c.code[0] ?? " ", c.code[1] ?? " "];
    if (c.code === "??") { unstaged.push(c); continue; }
    if (x !== " ") staged.push(c);
    if (y !== " ") unstaged.push(c);
  }
  return { staged, unstaged };
}

export function GitPane({ root }: { root: string }) {
  const api = useApi();
  const st = useAsync(() => api.call<RepoStatus>(M.GIT_STATUS, { root }), [api, root]);
  const log = useAsync(() => api.call<Commit[]>(M.GIT_LOG, { root, limit: 50 }), [api, root]);
  const [sel, setSel] = useState<Sel>(null);
  const diff = useAsync(
    () => (sel ? api.call<string>(M.GIT_DIFF, { root, file: sel.path, staged: sel.staged }) : Promise.resolve("")),
    [api, root, sel?.path, sel?.staged],
  );
  // atualiza quando um agente termina um turno
  useEffect(() => api.onNotification((n) => {
    if (n.method === M.EV_THREAD_STATE && n.params.state !== "running") { void st.reload(); void log.reload(); }
  }), [api, st.reload, log.reload]);

  const s = st.data;
  const { staged, unstaged } = splitChanges(s?.changes ?? []);
  const refresh = () => { void st.reload(); void log.reload(); };

  return (
    <div className="pane">
      <PaneHeader title="Git" actions={<button className="pane-btn" onClick={refresh} aria-label="Atualizar status" data-tip="Atualizar"><Icon name="refresh" size={15} /></button>} />
      <div className="branch-card">
        <Icon name="git-branch" size={16} />
        <div className="branch-info">
          <strong>{s?.branch ?? "…"}</strong>
          <span className="muted small">{s?.upstream ?? "sem upstream"}</span>
        </div>
        {s?.upstream && (
          <div className="sync">
            <span title="Commits à frente">↑{s.ahead}</span>
            <span title="Commits atrás">↓{s.behind}</span>
          </div>
        )}
      </div>
      {st.error && <div className="error" role="alert">{st.error}</div>}

      <Section title="No índice" count={staged.length}>
        {staged.map((c) => <ChangeRow key={`s:${c.path}`} c={c} ch={c.code[0]} active={sel?.staged === true && sel.path === c.path} onClick={() => setSel(toggle(sel, c.path, true))} />)}
        {s && !staged.length && <p className="pane-empty">Nada no índice.</p>}
      </Section>
      <Section title="Alterações" count={unstaged.length}>
        {unstaged.map((c) => <ChangeRow key={`u:${c.path}`} c={c} ch={c.code === "??" ? "?" : c.code[1]} active={sel?.staged === false && sel.path === c.path} onClick={() => setSel(toggle(sel, c.path, false))} />)}
        {s && !unstaged.length && <p className="pane-empty">Nenhuma alteração.</p>}
      </Section>

      {sel && (
        <div className="diff-card">
          <div className="diff-head">
            <Icon name="file" size={13} />
            <span className="label">{sel.path}</span>
            <span className="muted small">{sel.staged ? "no índice" : "fora do índice"}</span>
            <button className="pane-btn" onClick={() => setSel(null)} aria-label="Fechar diff"><Icon name="close" size={13} /></button>
          </div>
          <pre className="diff">{diff.data ? diff.data.split("\n").map((l, i) => (
            <div key={i} className={l.startsWith("+") && !l.startsWith("+++") ? "add" : l.startsWith("-") && !l.startsWith("---") ? "del" : l.startsWith("@@") ? "hunk" : ""}>{l || " "}</div>
          )) : <span className="muted">{diff.loading ? "Carregando…" : "Sem diff (arquivo novo ou binário)."}</span>}</pre>
        </div>
      )}

      <Section title="Histórico" count={log.data?.length} defaultOpen={false} icon="history">
        {log.error && <div className="error" role="alert">{log.error}</div>}
        <ul className="commits">
          {log.data?.map((c) => (
            <li key={c.hash}>
              <span className="commit-subject">{c.subject}</span>
              <span className="muted small"><code>{c.hash.slice(0, 7)}</code> · {c.author} · {new Date(c.date).toLocaleDateString("pt-BR")}</span>
            </li>
          ))}
        </ul>
      </Section>
    </div>
  );
}

function toggle(sel: Sel, path: string, staged: boolean): Sel {
  return sel && sel.path === path && sel.staged === staged ? null : { path, staged };
}

function Section({ title, count, children, defaultOpen = true, icon }: {
  title: string; count?: number; children: React.ReactNode; defaultOpen?: boolean; icon?: "history";
}) {
  return (
    <details className="git-section" open={defaultOpen}>
      <summary>
        {icon && <Icon name={icon} size={13} />}
        <span>{title}</span>
        {count !== undefined && <span className="count">{count}</span>}
      </summary>
      <div className="git-section-body">{children}</div>
    </details>
  );
}

function ChangeRow({ c, ch, active, onClick }: { c: FileChange; ch: string; active: boolean; onClick: () => void }) {
  const b = badge(ch);
  const slash = c.path.lastIndexOf("/");
  const name = c.path.slice(slash + 1);
  const dir = slash > 0 ? c.path.slice(0, slash) : "";
  return (
    <button className={`change-row ${active ? "active" : ""}`} onClick={onClick} title={c.path}>
      <Icon name="file" size={13} />
      <span className="change-name">{name}</span>
      <span className="change-dir">{dir}</span>
      <span className={`status-letter ${b.tone}`}>{b.letter}</span>
    </button>
  );
}
