import { useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Project } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { useAsync } from "../../hooks/useAsync";
import { pickFolder } from "../../lib/pickFolder";
import { SettingsDialog } from "../common/SettingsDialog";
import { ProjectItem } from "./ProjectItem";
import { AgentsStatus } from "./AgentsStatus";

export function Sidebar({ selection, onSelect }: { selection: Selection | null; onSelect: (s: Selection | null) => void }) {
  const api = useApi();
  const projects = useAsync(() => api.call<Project[]>(M.PROJECT_LIST), [api]);
  const [newPath, setNewPath] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);

  async function addProject(path = newPath) {
    if (!path.trim()) return;
    try {
      await api.call(M.PROJECT_ADD, { path: path.trim() });
      setNewPath("");
      setErr(null);
      await projects.reload();
    } catch (e) {
      setErr(String(e));
    }
  }

  async function importFolder() {
    try {
      const dir = await pickFolder();
      if (dir) await addProject(dir);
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
          <button className="frosted" onClick={() => void addProject()} title="Adicionar projeto pelo caminho">+</button>
        </div>
        <button className="frosted import-btn" onClick={() => void importFolder()}>Importar pasta…</button>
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
