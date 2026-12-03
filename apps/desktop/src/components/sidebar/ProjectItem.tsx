import { useState } from "react";
import { useApi } from "../../lib/api";
import { M, type Project, type Worktree } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { pressable } from "../../lib/a11y";
import { useAsync } from "../../hooks/useAsync";

export function ProjectItem({ project, selection, onSelect, onRemove }: {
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
