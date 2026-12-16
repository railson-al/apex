import { useCallback, useEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type PipelineSettings, type PipelineStage, type Settings, type StageConfig } from "../../lib/protocol";
import { DEFAULT_PIPELINE, cleanStageConfig } from "../../lib/tasks";
import { pipelineError } from "../tasks/PipelineSettings";

const SAVE_DELAY_MS = 400;

export type SaveState = "idle" | "saving" | "saved" | "error";

export function settingsError(s: Settings): string | null {
  if (!s.worktree_root.trim()) return "A pasta das worktrees não pode ficar vazia.";
  return pipelineError(s.pipeline);
}

/**
 * Configurações guardadas no daemon, salvas sozinhas pouco depois de cada
 * mudança. Valores inválidos ficam na tela mas não são enviados.
 */
export function useSettings() {
  const api = useApi();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [state, setState] = useState<SaveState>("idle");
  const pending = useRef<Settings | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  // um envio por vez: respostas fora de ordem não podem deixar o valor antigo por último
  const queue = useRef<Promise<unknown>>(Promise.resolve());

  const load = useCallback(() => {
    setError(null);
    // o objeto carregado é a base do salvamento: campos que a UI não edita seguem intactos
    api.call<Settings>(M.SETTINGS_GET).then(
      (v) => setSettings({ ...v, pipeline: { ...DEFAULT_PIPELINE, ...v.pipeline, stages: v.pipeline?.stages ?? {} } }),
      (e) => setError(String(e)),
    );
  }, [api]);
  useEffect(load, [load]);

  const flush = useCallback(() => {
    clearTimeout(timer.current);
    const next = pending.current;
    if (!next) return;
    pending.current = null;
    setState("saving");
    queue.current = queue.current.then(async () => {
      try {
        await api.call(M.SETTINGS_SET, { ...next, pipeline: withCleanStages(next.pipeline) });
        setError(null);
        if (!pending.current) setState("saved");
      } catch (e) {
        pending.current ??= next; // "Tentar de novo" reenvia
        setError(String(e));
        setState("error");
      }
    });
  }, [api]);

  // sair da página não perde a última mudança
  useEffect(() => flush, [flush]);

  function update(patch: Partial<Settings>) {
    if (!settings) return;
    const next = { ...settings, ...patch };
    setSettings(next);
    clearTimeout(timer.current);
    pending.current = settingsError(next) ? null : next;
    if (pending.current) timer.current = setTimeout(flush, SAVE_DELAY_MS);
  }

  return { settings, error, state, update, retry: settings ? flush : load };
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
