import { useState } from "react";
import { useApi } from "../lib/api";
import { M, type AgentStatus, type Project, type Worktree } from "../lib/protocol";
import type { Selection } from "../App";
import { pressable, useAsync } from "./useAsync";
import { SettingsDialog } from "./SettingsDialog";

export function Sidebar({ selection, onSelect }: { selection: Selection | null; onSelect: (s: Selection | null) => void }) {
  const api = useApi();
  const projects = useAsync(() => api.call<Project[]>(M.PROJECT_LIST), [api]);
  const [newPath, setNewPath] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);

  async function addProject() {
    if (!newPath.trim()) return;
    try {
      await api.call(M.PROJECT_ADD, { path: newPath.trim() });
      setNewPath("");
      setErr(null);
      await projects.reload();
    } catch (e) {
      setErr(String(e));
    }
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

  return (
    <aside className="sidebar">
      <section className="section grow">
        <header className="section-title">Projetos</header>
        <div className="row">
          <input
            aria-label="Caminho do repositório"
            placeholder="/caminho/do/repositorio"
            value={newPath}
            onChange={(e) => setNewPath(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && addProject()}
          />
          <button className="frosted" onClick={addProject} title="Adicionar projeto">+</button>
        </div>
        {(err || projects.error) && <div className="error">{err ?? projects.error}</div>}
        <ul className="tree">
          {projects.data?.map((p) => (
            <ProjectItem key={p.id} project={p} selection={selection} onSelect={onSelect} onRemove={() => removeProject(p)} />
          ))}
        </ul>
      </section>
      <AgentsStatus />
      <button className="settings-btn" onClick={() => setShowSettings(true)}>⚙ Configurações</button>
      {showSettings && <SettingsDialog onClose={() => setShowSettings(false)} />}
    </aside>
  );
}

function ProjectItem({ project, selection, onSelect, onRemove }: {
  project: Project; selection: Selection | null; onSelect: (s: Selection) => void; onRemove: () => void;
}) {
  const api = useApi();
  const [open, setOpen] = useState(true);
  const wts = useAsync(() => api.call<Worktree[]>(M.WORKTREE_LIST, { project_id: project.id }), [api, project.id]);
  const [branch, setBranch] = useState("");
  const [err, setErr] = useState<string | null>(null);

  async function addWorktree() {
    if (!branch.trim()) return;
    try {
      wts.setData(await api.call<Worktree[]>(M.WORKTREE_ADD, { project_id: project.id, branch: branch.trim() }));
      setBranch("");
      setErr(null);
    } catch (e) {
      setErr(String(e));
    }
  }

  async function removeWorktree(w: Worktree) {
    if (!confirm(`Remover a worktree ${w.path}?`)) return;
    try {
      wts.setData(await api.call<Worktree[]>(M.WORKTREE_REMOVE, { project_id: project.id, path: w.path }));
      if (selection?.worktree === w.path) onSelect({ project, worktree: project.path });
    } catch (e) {
      setErr(String(e));
    }
  }

  return (
    <li>
      <div className="item project">
        <button className="twisty" onClick={() => setOpen(!open)} aria-label={open ? "Recolher" : "Expandir"} aria-expanded={open}>{open ? "▾" : "▸"}</button>
        <span className="label" title={project.path}>{project.name}</span>
        <button className="ghost" onClick={onRemove} title="Remover projeto">×</button>
      </div>
      {open && (
        <ul>
          {wts.data?.map((w) => (
            <li key={w.path}>
              <div
                className={`item worktree ${selection?.worktree === w.path ? "active" : ""}`}
                {...pressable(() => onSelect({ project, worktree: w.path }))}
                title={w.path}
              >
                <span className="label">⎇ {w.branch ?? "(detached)"}{w.is_main ? " · principal" : ""}</span>
                {!w.is_main && (
                  <button className="ghost" onClick={(e) => { e.stopPropagation(); void removeWorktree(w); }} title="Remover worktree">×</button>
                )}
              </div>
            </li>
          ))}
          <li className="row indent">
            <input aria-label={`Novo branch em ${project.name}`} placeholder="novo branch / worktree" value={branch}
              onChange={(e) => setBranch(e.target.value)} onKeyDown={(e) => e.key === "Enter" && addWorktree()} />
            <button className="frosted" onClick={addWorktree} title="Criar worktree">+</button>
          </li>
          {(err || wts.error) && <li className="error">{err ?? wts.error}</li>}
        </ul>
      )}
    </li>
  );
}

export function AgentsStatus() {
  const api = useApi();
  const st = useAsync(() => api.call<AgentStatus[]>(M.AGENT_STATUS), [api]);
  return (
    <section className="section">
      <header className="section-title">
        Assinaturas <button className="ghost" onClick={() => st.reload()} aria-label="Atualizar assinaturas">↻</button>
      </header>
      {st.error && <div className="error">{st.error}</div>}
      <ul className="agents">
        {st.data?.map((a) => (
          <li key={a.agent} className="agent">
            <span className={`dot ${!a.installed ? "off" : a.logged_in === false ? "warn" : "on"}`} />
            <span className="agent-name">{a.agent}</span>
            <span className="muted small">
              {!a.installed ? "não instalado" : a.logged_in === false ? "sem login" : `${fmt(a.usage.input_tokens + a.usage.output_tokens)} tokens · ${a.usage.turns} turnos${a.usage.cost_usd ? ` · $${a.usage.cost_usd.toFixed(2)}` : ""}`}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function fmt(n: number) {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}
