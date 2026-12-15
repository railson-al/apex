import { useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { INSTALL_METHOD_LABEL, M, type AgentKind, type AgentUpdate, type AgentUpdateProgress } from "../../lib/protocol";
import { formatBytes, readAppMemory } from "../../lib/appMemory";
import { useAsync } from "../../hooks/useAsync";
import { AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";

const MEMORY_EVERY_MS = 5_000;
const UPDATES_EVERY_MS = 60 * 60 * 1000; // o daemon guarda em cache por 6h

/** Rodapé discreto: atualizações das CLIs e RAM do app, no canto direito. */
export function Footer({ readMemory = readAppMemory }: { readMemory?: () => Promise<number | null> }) {
  const api = useApi();
  const [mem, setMem] = useState<number | null>(null);
  const [force, setForce] = useState(0);
  const updates = useAsync(
    () => api.call<AgentUpdate[]>(M.AGENT_UPDATES, force ? { force: true } : null),
    [api, force],
  );
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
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

  useEffect(() => {
    let alive = true;
    const tick = () => readMemory().then((b) => alive && setMem(b), () => alive && setMem(null));
    void tick();
    const id = setInterval(tick, MEMORY_EVERY_MS);
    return () => { alive = false; clearInterval(id); };
  }, [readMemory]);

  useEffect(() => {
    const id = setInterval(() => void updates.reload(), UPDATES_EVERY_MS);
    return () => clearInterval(id);
  }, [updates.reload]);

  // fecha o painel com Esc (o foco volta ao botão) ou ao clicar fora
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      setOpen(false);
      box.current?.querySelector("button")?.focus();
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => { window.removeEventListener("mousedown", onDown); window.removeEventListener("keydown", onKey); };
  }, [open]);

  const installed = updates.data?.filter((u) => u.installed_version) ?? [];
  const pending = installed.filter((u) => u.update_available);
  const failed = installed.length > 0 && installed.every((u) => u.error);

  const running = Object.values(runs).filter((r) => r?.state === "running").map((r) => r!.agent);
  let summary: string;
  if (running.length) summary = `Atualizando ${running.map((a) => AGENT_META[a].name).join(", ")}…`;
  else if (updates.loading && !updates.data) summary = "Verificando CLIs…";
  else if (updates.error || failed) summary = "Não foi possível verificar as CLIs";
  else if (pending.length === 1) summary = `${AGENT_META[pending[0].agent].name} ${pending[0].latest_version} disponível`;
  else if (pending.length > 1) summary = `${pending.length} atualizações de CLI`;
  else summary = "CLIs atualizadas";

  async function copy(cmd: string) {
    try {
      await navigator.clipboard.writeText(cmd);
      setCopied(cmd);
      setTimeout(() => setCopied(null), 1500);
    } catch { /* área de transferência indisponível */ }
  }

  return (
    <footer className="app-footer">
      <div className="footer-right" ref={box}>
        <button
          className={`footer-item ${pending.length ? "has-update" : ""}`}
          onClick={() => setOpen((o) => !o)} aria-expanded={open} aria-label={`Atualizações das CLIs: ${summary}`}
        >
          <Icon name={pending.length ? "zap" : "check"} size={12} />
          <span>{summary}</span>
        </button>
        {open && (
          <div className="footer-popover" role="dialog" aria-label="Atualizações das CLIs">
            <div className="row space">
              <span className="section-title">CLIs de assinatura</span>
              <button className="ghost small" onClick={() => setForce((f) => f + 1)} disabled={updates.loading}>
                {updates.loading ? "verificando…" : "verificar agora"}
              </button>
            </div>
            {updates.error && <div className="error" role="alert">{updates.error}</div>}
            <ul className="update-list">
              {updates.data?.map((u) => {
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
                        <button className="small update-btn" onClick={() => void runUpdate(u.agent)} title={u.update_command ?? undefined}>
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
          </div>
        )}
        {mem !== null && (
          <span className="footer-item" title="Memória usada pelo app, webview e daemon">
            <span className="mono">RAM {formatBytes(mem)}</span>
          </span>
        )}
      </div>
    </footer>
  );
}
