import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { INSTALL_METHOD_LABEL, M, type AgentKind, type AgentUpdate, type AgentUpdateProgress } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { AGENT_META } from "../common/AgentIcon";

type Runs = Partial<Record<AgentKind, AgentUpdateProgress>>;

/** Versões das CLIs e as atualizações em andamento. */
export function useAgentUpdates() {
  const api = useApi();
  const [force, setForce] = useState(0);
  const updates = useAsync(
    () => api.call<AgentUpdate[]>(M.AGENT_UPDATES, force ? { force: true } : null),
    [api, force],
  );
  const [runs, setRuns] = useState<Partial<Record<AgentKind, AgentUpdateProgress>>>({});

  // progresso das atualizações disparadas (vem do daemon por notificação)
  useEffect(
    () => api.onNotification((n) => {
      if (n.method !== M.EV_AGENT_UPDATE) return;
      const p = n.params as AgentUpdateProgress;
      setRuns((r) => ({ ...r, [p.agent]: p }));
      if (p.update) updates.setData((list) => list?.map((u) => (u.agent === p.agent ? p.update! : u)) ?? list);
    }),
    [api, updates.setData],
  );

  async function runUpdate(agent: AgentKind) {
    setRuns((r) => ({ ...r, [agent]: { agent, state: "running" } }));
    try {
      await api.call(M.AGENT_UPDATE_RUN, { agent });
    } catch (e) {
      setRuns((r) => ({ ...r, [agent]: { agent, state: "error", output: String(e) } }));
    }
  }

  return { updates, runs, runUpdate, check: () => setForce((f) => f + 1) };
}

export function UpdateList({ updates, runs, onRun }: {
  updates: AgentUpdate[] | null; runs: Runs; onRun: (agent: AgentKind) => Promise<void>;
}) {
  const [copied, setCopied] = useState<string | null>(null);

  async function copy(cmd: string) {
    try {
      await navigator.clipboard.writeText(cmd);
      setCopied(cmd);
      setTimeout(() => setCopied(null), 1500);
    } catch { /* área de transferência indisponível */ }
  }

  return (
      <ul className="update-list">
        {updates?.map((u) => {
          const run = runs[u.agent];
          return (
          <li key={u.agent}>
            <div className="update-row">
            <span className="agent-name">
              {AGENT_META[u.agent].name}
              {u.install_method && <span className="faint method">{INSTALL_METHOD_LABEL[u.install_method]}</span>}
            </span>
            {run?.state === "running" ? (
              <span className="muted updating"><span className="spinner" /> atualizando…</span>
            ) : !u.installed_version ? (
              <span className="faint">não instalada</span>
            ) : u.update_available ? (
              <>
                <span className="mono">{u.installed_version} → <strong>{u.latest_version}</strong></span>
                {u.can_run ? (
                  <button className="small update-btn" onClick={() => void onRun(u.agent)} title={u.update_command ?? undefined}>
                    Atualizar
                  </button>
                ) : u.update_command ? (
                  <button className="ghost small" onClick={() => void copy(u.update_command!)} title={u.update_command}>
                    {copied === u.update_command ? "copiado" : u.self_update ? `copiar “${u.update_command}”` : "copiar comando"}
                  </button>
                ) : (
                  <span className="faint small" title="Atualize pelo gerenciador que instalou esta CLI">atualize manualmente</span>
                )}
              </>
            ) : u.error ? (
              <span className="faint" title={u.error}>{u.installed_version} · sem verificação</span>
            ) : (
              <span className="mono muted">{u.installed_version} · atual</span>
            )}
            </div>
            {run?.state === "done" && <div className="update-result ok small">Atualizado{u.installed_version ? ` para ${u.installed_version}` : ""}.</div>}
            {run?.state === "error" && (
              <details className="update-result err small">
                <summary>Falha ao atualizar</summary>
                <pre>{run.output}</pre>
              </details>
            )}
          </li>
          );
        })}
      </ul>
  );
}
