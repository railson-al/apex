import { useEffect, useState } from "react";
import { useApi } from "../lib/api";
import { M, type Commit, type FileNode, type PullRequest, type RepoStatus } from "../lib/protocol";
import { pressable, useAsync } from "./useAsync";
import { FileTree } from "./FileTree";
import { Editor } from "./Editor";
import { confirmDiscard } from "../lib/unsaved";

type Tab = "changes" | "log" | "prs" | "files";

export function RightPanel({ root }: { root: string | null }) {
  const [tab, setTab] = useState<Tab>("changes");
  // arquivo aberto é por worktree: trocar de root descarta a seleção na mesma renderização
  const [opened, setOpened] = useState<{ root: string; path: string } | null>(null);
  const openFile = opened && opened.root === root ? opened.path : null;
  const setOpenFile = (path: string | null) => {
    if (path === openFile) return;
    if (!confirmDiscard()) return;
    setOpened(path && root ? { root, path } : null);
  };
  // A aba Arquivos fica montada (só escondida) depois da 1ª visita, para não
  // perder o conteúdo do editor ao alternar entre abas.
  const [filesMounted, setFilesMounted] = useState(false);
  useEffect(() => { if (tab === "files") setFilesMounted(true); }, [tab]);

  return (
    <aside className="right">
      <nav className="tabs" role="tablist">
        {(["changes", "log", "prs", "files"] as Tab[]).map((t) => (
          <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? "active" : ""} onClick={() => setTab(t)}>
            {{ changes: "Alterações", log: "Histórico", prs: "PRs", files: "Arquivos" }[t]}
          </button>
        ))}
      </nav>
      {!root ? (
        <div className="empty"><p>Selecione uma worktree.</p></div>
      ) : (
        <div className="right-body">
          {tab === "changes" && <Changes key={root} root={root} />}
          {tab === "log" && <Log key={root} root={root} />}
          {tab === "prs" && <Prs key={root} root={root} />}
          {(tab === "files" || filesMounted) && (
            <div className="tab-pane" hidden={tab !== "files"}>
              <Files key={root} root={root} openFile={openFile} setOpenFile={setOpenFile} />
            </div>
          )}
        </div>
      )}
    </aside>
  );
}

function Changes({ root }: { root: string }) {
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

function Log({ root }: { root: string }) {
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

function Prs({ root }: { root: string }) {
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

function Files({ root, openFile, setOpenFile }: { root: string; openFile: string | null; setOpenFile: (p: string | null) => void }) {
  const api = useApi();
  const tree = useAsync(() => api.call<FileNode[]>(M.FS_TREE, { root }), [api, root]);
  return (
    <div className="files">
      <div className="files-tree">
        {tree.error && <div className="error">{tree.error}</div>}
        {tree.data && <FileTree nodes={tree.data} onOpen={setOpenFile} selected={openFile} />}
      </div>
      {openFile && <Editor key={`${root}:${openFile}`} root={root} path={openFile} onClose={() => setOpenFile(null)} />}
    </div>
  );
}
