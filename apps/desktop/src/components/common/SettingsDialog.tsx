import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { applyTheme } from "../../lib/theme";
import { AGENT_META } from "./AgentIcon";
import { Modal } from "./Modal";
import { AGENTS, M, type AgentKind, type PipelineSettings, type PipelineStage, type Settings, type StageConfig } from "../../lib/protocol";
import { DEFAULT_PIPELINE, cleanStageConfig } from "../../lib/tasks";
import { PipelineSettingsForm, pipelineError } from "../tasks/PipelineSettings";
import "../tasks/tasks.css";

export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const api = useApi();
  const [s, setS] = useState<Settings | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    // o objeto carregado é a base do salvamento: campos que a UI não edita (ex.: pipeline) seguem intactos
    api.call<Settings>(M.SETTINGS_GET).then(
      (v) => setS({ ...v, pipeline: { ...DEFAULT_PIPELINE, ...v.pipeline, stages: v.pipeline?.stages ?? {} } }),
      (e) => setErr(String(e)),
    );
  }, [api]);

  const pipeErr = s ? pipelineError(s.pipeline) : null;

  async function save() {
    if (!s || pipeErr) return;
    setBusy(true);
    try {
      await api.call(M.SETTINGS_SET, { ...s, pipeline: withCleanStages(s.pipeline) });
      applyTheme(s.theme);
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Configurações" onClose={onClose} className="settings-modal">
      <div className="settings-body">
        {err && <div className="error" role="alert">{err}</div>}
        {s && (
          <>
            <section className="settings-section">
              <label>Agente padrão
                <select value={s.default_agent} onChange={(e) => setS({ ...s, default_agent: e.target.value as AgentKind })}>
                  {AGENTS.map((a) => <option key={a} value={a}>{AGENT_META[a].name}</option>)}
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
            </section>

            <section className="settings-section pipeline-section" aria-labelledby="pipeline-settings-title">
              <h4 id="pipeline-settings-title" className="task-section-title">Pipeline de Tasks</h4>
              <p className="muted small settings-hint">
                Valores em branco herdam: task, projeto, configuração global, depois o padrão da CLI.
              </p>
              <PipelineSettingsForm
                value={s.pipeline}
                defaultAgent={s.default_agent}
                onChange={(pipeline: PipelineSettings) => setS({ ...s, pipeline })}
              />
              {pipeErr && <div className="error small" role="alert">{pipeErr}</div>}
            </section>
          </>
        )}
      </div>
      <div className="row end">
        <button className="ghost" onClick={onClose}>Cancelar</button>
        <button onClick={save} disabled={!s || busy || !!pipeErr}>Salvar</button>
      </div>
    </Modal>
  );
}

/** Descarta etapas vazias; mantém todos os outros campos do pipeline como vieram. */
function withCleanStages(p: PipelineSettings): PipelineSettings {
  const stages: Partial<Record<PipelineStage, StageConfig>> = {};
  for (const [k, v] of Object.entries(p.stages ?? {}) as [PipelineStage, StageConfig | undefined][]) {
    const c = cleanStageConfig(v);
    if (c) stages[k] = c;
  }
  return { ...p, stages };
}
