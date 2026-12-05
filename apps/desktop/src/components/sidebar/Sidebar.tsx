import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Project, type Thread } from "../../lib/protocol";
import { aggregateStatus, useActivityVersion } from "../../lib/activity";
import { ProjectIcon } from "./ProjectIcon";
import { StatusIcon } from "./StatusIcon";
import type { Selection } from "../../lib/selection";
import { useAsync } from "../../hooks/useAsync";
import { SettingsDialog } from "../common/SettingsDialog";
import { Icon } from "../common/Icon";
import { useSideTips } from "../common/SideTip";
import { ProjectItem } from "./ProjectItem";
import { AgentsStatus } from "./AgentsStatus";
import { NewProjectDialog } from "./NewProjectDialog";
import { NewThreadDialog } from "./NewThreadDialog";

export function Sidebar({ selection, onSelect, compact = false }: {
  selection: Selection | null; onSelect: (s: Selection | null, threadId?: string) => void;
  /** Modo recolhido: só ícones (ações, projetos, assinaturas, configurações). */
  compact?: boolean;
}) {
  const api = useApi();
  const projects = useAsync(() => api.call<Project[]>(M.PROJECT_LIST), [api]);
  const [err, setErr] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"project" | "thread" | "settings" | null>(null);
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
    if (!confirm(`Remover o projeto "${p.name}" do Asaf? (os arquivos não são apagados)`)) return;
    try {
      await api.call(M.PROJECT_REMOVE, { id: p.id });
      if (selection?.project.id === p.id) onSelect(null);
      await projects.reload();
    } catch (e) {
      setErr(String(e));
    }
  }

  const sideTips = useSideTips();
  const dialogs = (
    <>
      {dialog === "settings" && <SettingsDialog onClose={() => setDialog(null)} />}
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
    </>
  );

  if (compact) {
    return (
      <aside className="sidebar compact" aria-label="Barra lateral recolhida" {...sideTips.handlers}>
        <nav className="rail-col">
          <button className="rail-icon" aria-label="Nova thread" data-side-tip="Nova thread" onClick={() => setDialog("thread")}>
            <Icon name="chat" size={17} />
          </button>
          <button className="rail-icon" aria-label="Novo projeto" data-side-tip="Novo projeto" onClick={() => setDialog("project")}>
            <Icon name="folder-plus" size={17} />
          </button>
        </nav>
        <ul className="rail-col grow" aria-label="Projetos">
          {projects.data?.map((p) => (
            <CompactProject
              key={p.id} project={p} active={selection?.project.id === p.id}
              onSelect={() => { if (selection?.project.id !== p.id) onSelect({ project: p, worktree: p.path }); }}
            />
          ))}
        </ul>
        <AgentsStatus compact />
        <button className="rail-icon" aria-label="Configurações" data-side-tip="Configurações" onClick={() => setDialog("settings")}>
          <Icon name="settings" size={17} />
        </button>
        {dialogs}
        {sideTips.tip}
      </aside>
    );
  }

  return (
    <aside className="sidebar">
      <nav className="quick-actions">
        <button className="action" onClick={() => setDialog("thread")}>
          <Icon name="chat" size={16} /> Nova thread
        </button>
        <button className="action" onClick={() => setDialog("project")}>
          <Icon name="folder-plus" size={16} /> Novo projeto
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
        {(err || projects.error) && <div className="error">{err ?? projects.error}</div>}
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

      <AgentsStatus />
      <button className="settings-btn" onClick={() => setDialog("settings")}>
        <Icon name="settings" size={15} /> Configurações
      </button>

      {dialogs}
    </aside>
  );
}

/** Projeto no modo recolhido: ícone, tooltip com o nome e status das threads. */
function CompactProject({ project, active, onSelect }: { project: Project; active: boolean; onSelect: () => void }) {
  const api = useApi();
  const threads = useAsync(() => api.call<Thread[]>(M.THREAD_LIST, { project_id: project.id }), [api, project.id]);
  useActivityVersion();
  const reload = threads.reload;
  useEffect(() => api.onNotification((n) => { if (n.method === M.EV_THREAD_STATE) void reload(); }), [api, reload]);
  return (
    <li>
      <button
        className={`rail-icon ${active ? "active" : ""}`} aria-label={project.name} aria-current={active || undefined}
        data-side-tip={project.name} onClick={onSelect}
      >
        <ProjectIcon project={project} size={17} />
        <span className="rail-status"><StatusIcon status={aggregateStatus(threads.data ?? [])} /></span>
      </button>
    </li>
  );
}
