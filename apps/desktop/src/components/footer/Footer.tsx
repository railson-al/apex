import { useEffect, useRef, useState } from "react";
import { formatBytes, readAppMemory } from "../../lib/appMemory";
import { UpdateList, useAgentUpdates } from "./agentUpdates";
import { AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";

const MEMORY_EVERY_MS = 5_000;
const UPDATES_EVERY_MS = 60 * 60 * 1000; // o daemon guarda em cache por 6h

/** Rodapé discreto: atualizações das CLIs e RAM do app, no canto direito. */
export function Footer({ readMemory = readAppMemory }: { readMemory?: () => Promise<number | null> }) {
  const [mem, setMem] = useState<number | null>(null);
  const { updates, runs, runUpdate, check } = useAgentUpdates();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);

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
              <button className="ghost small" onClick={check} disabled={updates.loading}>
                {updates.loading ? "verificando…" : "verificar agora"}
              </button>
            </div>
            {updates.error && <div className="error" role="alert">{updates.error}</div>}
            <UpdateList updates={updates.data} runs={runs} onRun={runUpdate} />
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
