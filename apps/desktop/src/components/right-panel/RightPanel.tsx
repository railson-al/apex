import { useEffect, useState } from "react";
import { confirmDiscard } from "../../lib/unsaved";
import { ChangesPane } from "./ChangesPane";
import { LogPane } from "./LogPane";
import { PrsPane } from "./PrsPane";
import { FilesPane } from "./FilesPane";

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
          {tab === "changes" && <ChangesPane key={root} root={root} />}
          {tab === "log" && <LogPane key={root} root={root} />}
          {tab === "prs" && <PrsPane key={root} root={root} />}
          {(tab === "files" || filesMounted) && (
            <div className="tab-pane" hidden={tab !== "files"}>
              <FilesPane key={root} root={root} openFile={openFile} setOpenFile={setOpenFile} />
            </div>
          )}
        </div>
      )}
    </aside>
  );
}
