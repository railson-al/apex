import { useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { M, ERR_WORKTREE_DIRTY, rpcErrorCode, rpcErrorMessage, type Project, type Thread, type Worktree } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { pressable } from "../../lib/a11y";
import { aggregateStatus, useActivityVersion } from "../../lib/activity";
import { confirmAction } from "../../lib/confirm";
import { useAsync } from "../../hooks/useAsync";
import { ActionMenu } from "../common/ActionMenu";
import { Icon } from "../common/Icon";
import { Modal } from "../common/Modal";
import { ProjectIcon } from "./ProjectIcon";
import { StatusIcon } from "./StatusIcon";
import { ProjectPipelineDialog } from "../tasks/PipelineOverrides";

export function ProjectItem({ project, selection, open, onToggle, onSelect, onRemove }: {
  project: Project; selection: Selection | null; open: boolean; onToggle: () => void;
  onSelect: (s: Selection) => void; onRemove: () => void;
}) {
  const api = useApi();
  const wts = useAsync(() => api.call<Worktree[]>(M.WORKTREE_LIST, { project_id: project.id }), [api, project.id]);
  const threads = useAsync(() => api.call<Thread[]>(M.THREAD_LIST, { project_id: project.id }), [api, project.id]);
  useActivityVersion();
  const known = useRef<Thread[] | null>(null);
  known.current = threads.data;
  // estado persistido das threads (running/error) muda via notificação
  useEffect(
    () => api.onNotification((n) => {
      if (n.method !== M.EV_THREAD_STATE) return;
      if (known.current?.some((t) => t.id === n.params.thread_id)) {
        threads.setData((ts) => ts?.map((t) => (t.id === n.params.thread_id ? { ...t, state: n.params.state } : t)) ?? ts);
      } else void threads.reload(); // pode ser uma thread nova deste projeto
    }),
    [api, threads.setData, threads.reload],
  );
  // thread nova criada nesta worktree (pelo painel ou pelo diálogo)
  useEffect(() => { if (selection?.project.id === project.id) void threads.reload(); }, [selection, project.id, threads.reload]);

  const [branch, setBranch] = useState("");
  const [adding, setAdding] = useState(false);
  const [configuring, setConfiguring] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const projectStatus = aggregateStatus(threads.data ?? []);

  async function addWorktree() {
    if (!branch.trim()) return;
    try {
      wts.setData(await api.call<Worktree[]>(M.WORKTREE_ADD, { project_id: project.id, branch: branch.trim() }));
      setBranch("");
      setAdding(false);
      setErr(null);
    } catch (e) {
      setErr(String(e));
    }
  }

  const [forceTarget, setForceTarget] = useState<Worktree | null>(null);

  async function removeWorktree(w: Worktree, force = false) {
    if (!force && !(await confirmAction({ title: "Remover worktree?", body: `A pasta ${w.path} será apagada do disco.`, action: "Remover" }))) return;
    try {
      wts.setData(await api.call<Worktree[]>(M.WORKTREE_REMOVE, { project_id: project.id, path: w.path, force }));
      if (selection?.worktree === w.path) onSelect({ project, worktree: project.path });
      setForceTarget(null);
      setErr(null);
    } catch (e) {
      // git recusa remover worktree suja: oferece remoção forçada com confirmação explícita
      if (!force && rpcErrorCode(e) === ERR_WORKTREE_DIRTY) { setErr(null); setForceTarget(w); return; }
      setForceTarget(null);
      setErr(rpcErrorMessage(e));
    }
  }

  return (
    <li className="project-node">
      <div className="item project" {...pressable(onToggle)} aria-expanded={open} title={project.path}>
        <span className="item-lead">
          <ProjectIcon project={project} size={18} />
          <Icon name="chevron" size={14} className={`chev ${open ? "open" : ""}`} />
        </span>
        <span className="label">{project.name}</span>
        {!open && <StatusIcon status={projectStatus} />}
        {/* o menu é um portal, mas no React seus eventos ainda subiriam até a linha */}
        <span className="item-actions" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()}>
          <ActionMenu
            className="ghost icon-btn" label={`Ações do projeto ${project.name}`}
            actions={[
              [{ label: "Agentes do projeto", icon: "settings", onSelect: () => setConfiguring(true) }],
              [{ label: "Remover projeto", icon: "trash", danger: true, onSelect: onRemove }],
            ]}
          >
            <Icon name="more" size={16} />
          </ActionMenu>
          <button
            className="ghost icon-btn" aria-label={`Nova worktree em ${project.name}`} title="Nova worktree"
            onClick={() => { setAdding((a) => !a); if (!open) onToggle(); }}
          >
            <Icon name="plus" size={16} />
          </button>
        </span>
      </div>
      {open && (
        <ul className="worktrees">
          {wts.data?.map((w) => {
            const status = aggregateStatus((threads.data ?? []).filter((t) => t.worktree_path === w.path));
            return (
              <li key={w.path}>
                <div
                  className={`item worktree ${selection?.worktree === w.path ? "active" : ""}`}
                  {...pressable(() => onSelect({ project, worktree: w.path }))}
                  title={w.path}
                >
                  <Icon name="branch" size={14} className="wt-icon" />
                  <span className="label">{w.branch ?? "HEAD destacado"}{w.is_main ? <span className="muted"> · principal</span> : null}</span>
                  <StatusIcon status={status} />
                  {!w.is_main && (
                    <span className="item-actions">
                      <button className="ghost icon-btn" onClick={(e) => { e.stopPropagation(); void removeWorktree(w); }} aria-label={`Remover worktree ${w.branch ?? w.path}`} title="Remover worktree">
                        <Icon name="close" size={13} />
                      </button>
                    </span>
                  )}
                </div>
              </li>
            );
          })}
          {adding && (
            <li className="row new-wt">
              <input autoFocus aria-label={`Novo branch em ${project.name}`} placeholder="nome do novo branch" value={branch}
                onChange={(e) => setBranch(e.target.value)}
                onKeyDown={(e) => { if (e.key === "Enter") void addWorktree(); if (e.key === "Escape") setAdding(false); }} />
            </li>
          )}
          {(err || wts.error) && <li><div className="error" role="alert">{err ?? wts.error}</div></li>}
        </ul>
      )}
      {forceTarget && (
        <Modal title="Remover worktree com alterações" onClose={() => setForceTarget(null)}>
          <p>A worktree <code>{forceTarget.branch ?? forceTarget.path}</code> tem alterações não commitadas ou arquivos novos. Removê-la apaga esses arquivos de forma definitiva.</p>
          <p className="muted">Commits já feitos continuam na branch.</p>
          <div className="row end">
            <button type="button" className="ghost" onClick={() => setForceTarget(null)}>Cancelar</button>
            <button type="button" className="danger" onClick={() => void removeWorktree(forceTarget, true)}>Remover mesmo assim</button>
          </div>
        </Modal>
      )}
      {configuring && <ProjectPipelineDialog project={project} onClose={() => setConfiguring(false)} />}
    </li>
  );
}
