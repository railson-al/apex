import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Project } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { confirmAction } from "../../lib/confirm";
import { useAsync } from "../../hooks/useAsync";
import { Icon } from "../common/Icon";
import { ProjectItem } from "./ProjectItem";
import { NewProjectDialog } from "./NewProjectDialog";
import { NewThreadDialog } from "./NewThreadDialog";

/** Painel de projetos (árvore projeto → worktree). Seções, limites e configurações ficam no NavRail, que a envolve. */
export function Sidebar({ selection, onSelect }: {
  selection: Selection | null; onSelect: (s: Selection | null, threadId?: string) => void;
}) {
  const api = useApi();
  const projects = useAsync(() => api.call<Project[]>(M.PROJECT_LIST), [api]);
  useEffect(() => api.onNotification((n) => {
    if (n.method === M.EV_PROJECT_UPDATED) void projects.reload();
  }), [api, projects.reload]);
  const [err, setErr] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"project" | "thread" | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const allCollapsed = !!projects.data?.length && projects.data.every((p) => collapsed.has(p.id));

  function toggle(id: string) {
    setCollapsed((c) => {
      const n = new Set(c);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  }

  async function removeProject(p: Project) {
    if (!(await confirmAction({ title: "Remover projeto?", body: `"${p.name}" sai do Apex e as conversas dele são apagadas. Os arquivos no disco não são apagados.`, action: "Remover" }))) return;
    try {
      await api.call(M.PROJECT_REMOVE, { id: p.id });
      if (selection?.project.id === p.id) onSelect(null);
      await projects.reload();
    } catch (e) {
      setErr(String(e));
    }
  }

  return (
    <aside className="sidebar" aria-label="Projetos">
      <nav className="quick-actions">
        <button className="action" onClick={() => setDialog("thread")}>
          <Icon name="chat" size={18} /> Nova thread
        </button>
        <button className="action" onClick={() => setDialog("project")}>
          <Icon name="folder-plus" size={18} /> Novo projeto
        </button>
      </nav>

      <section className="section grow">
        <header className="section-title">
          Projetos
          {!!projects.data?.length && (
            <button
              className="ghost icon-btn"
              onClick={() => setCollapsed(allCollapsed ? new Set() : new Set(projects.data!.map((p) => p.id)))}
              aria-label={allCollapsed ? "Expandir todos os projetos" : "Recolher todos os projetos"}
              title={allCollapsed ? "Expandir todos" : "Recolher todos"}
            >
              <Icon name={allCollapsed ? "expand-all" : "collapse-all"} size={14} />
            </button>
          )}
        </header>
        {(err || projects.error) && <div className="error" role="alert">{err ?? projects.error}</div>}
        {projects.data?.length === 0 && <p className="muted small hint">Nenhum projeto ainda. Use “Novo projeto” para importar uma pasta.</p>}
        <ul className="tree">
          {projects.data?.map((p) => (
            <ProjectItem
              key={p.id} project={p} selection={selection} open={!collapsed.has(p.id)} onToggle={() => toggle(p.id)}
              onSelect={onSelect} onRemove={() => void removeProject(p)}
            />
          ))}
        </ul>
      </section>

      {dialog === "project" && (
        <NewProjectDialog
          onClose={() => setDialog(null)}
          onCreated={(p) => { setDialog(null); setErr(null); void projects.reload(); onSelect({ project: p, worktree: p.path }); }}
        />
      )}
      {dialog === "thread" && (
        <NewThreadDialog
          projects={projects.data ?? []} initial={selection} onClose={() => setDialog(null)}
          onCreated={(sel, id) => { setDialog(null); onSelect(sel, id); }}
        />
      )}
    </aside>
  );
}
