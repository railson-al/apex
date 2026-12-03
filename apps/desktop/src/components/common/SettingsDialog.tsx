import { useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { AGENTS, M, type AgentKind, type Settings } from "../../lib/protocol";

export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const api = useApi();
  const [s, setS] = useState<Settings | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.focus();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  useEffect(() => {
    api.call<Settings>(M.SETTINGS_GET).then(setS, (e) => setErr(String(e)));
  }, [api]);

  async function save() {
    if (!s) return;
    try {
      await api.call(M.SETTINGS_SET, s);
      document.documentElement.dataset.theme = s.theme;
      onClose();
    } catch (e) {
      setErr(String(e));
    }
  }

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" role="dialog" aria-modal="true" aria-label="Configurações" tabIndex={-1} ref={ref} onClick={(e) => e.stopPropagation()}>
        <h3>Configurações</h3>
        {err && <div className="error">{err}</div>}
        {s && (
          <>
            <label>Agente padrão
              <select value={s.default_agent} onChange={(e) => setS({ ...s, default_agent: e.target.value as AgentKind })}>
                {AGENTS.map((a) => <option key={a}>{a}</option>)}
              </select>
            </label>
            <label>Tema
              <select value={s.theme} onChange={(e) => setS({ ...s, theme: e.target.value })}>
                <option value="dark">escuro</option>
                <option value="light">claro</option>
              </select>
            </label>
            <label>Pasta das worktrees
              <input value={s.worktree_root} onChange={(e) => setS({ ...s, worktree_root: e.target.value })} />
            </label>
          </>
        )}
        <div className="row end">
          <button className="ghost" onClick={onClose}>Cancelar</button>
          <button onClick={save} disabled={!s}>Salvar</button>
        </div>
      </div>
    </div>
  );
}
