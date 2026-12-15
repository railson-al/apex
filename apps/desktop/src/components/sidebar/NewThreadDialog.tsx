import { useState } from "react";
import { useApi } from "../../lib/api";
import { AGENTS, M, type AgentKind, type Project, type Thread, type Worktree } from "../../lib/protocol";
import type { Selection } from "../../lib/selection";
import { useAsync } from "../../hooks/useAsync";
import { AGENT_META } from "../common/AgentIcon";
import { Modal } from "../common/Modal";

/** Cria rapidamente uma thread em qualquer projeto/worktree. */
export function NewThreadDialog({ projects, initial, onClose, onCreated }: {
  projects: Project[]; initial: Selection | null; onClose: () => void; onCreated: (sel: Selection, threadId: string) => void;
}) {
  const api = useApi();
  const [projectId, setProjectId] = useState(initial?.project.id ?? projects[0]?.id ?? "");
  const project = projects.find((p) => p.id === projectId) ?? null;
  const wts = useAsync(
    () => (projectId ? api.call<Worktree[]>(M.WORKTREE_LIST, { project_id: projectId }) : Promise.resolve([])),
    [api, projectId],
  );
  const [worktree, setWorktree] = useState(initial?.worktree ?? "");
  const wt = wts.data?.find((w) => w.path === worktree)?.path ?? wts.data?.find((w) => w.is_main)?.path ?? wts.data?.[0]?.path ?? "";
  const [agent, setAgent] = useState<AgentKind | "">("");
  const [err, setErr] = useState<string | null>(null);

  async function create() {
    if (!project || !wt) return;
    try {
      const t = await api.call<Thread>(M.THREAD_CREATE, { project_id: project.id, worktree_path: wt, ...(agent ? { agent } : {}) });
      onCreated({ project, worktree: wt }, t.id);
    } catch (e) {
      setErr(String(e));
    }
  }

  return (
    <Modal title="Nova thread" onClose={onClose}>
      {(err || wts.error) && <div className="error" role="alert">{err ?? wts.error}</div>}
      {projects.length === 0 ? (
        <p className="muted">Importe um projeto primeiro.</p>
      ) : (
        <>
          <label>Projeto
            <select value={projectId} onChange={(e) => { setProjectId(e.target.value); setWorktree(""); }}>
              {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
          <label>Worktree
            <select value={wt} onChange={(e) => setWorktree(e.target.value)} disabled={!wts.data?.length}>
              {wts.data?.map((w) => <option key={w.path} value={w.path}>{w.branch ?? "HEAD destacado"}{w.is_main ? " · principal" : ""}</option>)}
            </select>
          </label>
          <label>Modelo de IA
            <select value={agent} onChange={(e) => setAgent(e.target.value as AgentKind | "")}>
              <option value="">{project?.default_agent ? `padrão do projeto (${AGENT_META[project.default_agent].name})` : "padrão do app"}</option>
              {AGENTS.map((a) => <option key={a} value={a}>{AGENT_META[a].name}</option>)}
            </select>
          </label>
        </>
      )}
      <div className="row end">
        <button className="ghost" onClick={onClose}>Cancelar</button>
        <button onClick={() => void create()} disabled={!project || !wt}>Criar thread</button>
      </div>
    </Modal>
  );
}
