import { useState } from "react";
import type { Project, Task, TaskCreateParams } from "../../lib/protocol";
import { LEGACY_STORAGE_KEY, legacyStage, loadLegacyTasks, type LegacyTask } from "../../lib/tasks";

/**
 * Aviso discreto com as tasks do quadro antigo (localStorage). Importa para um projeto
 * com `task.create`; só apaga a chave quando todas foram criadas.
 */
export function LegacyImportBanner({ projects, create }: {
  projects: Project[];
  create: (p: TaskCreateParams) => Promise<Task>;
}) {
  const [legacy, setLegacy] = useState<LegacyTask[]>(loadLegacyTasks);
  const [picking, setPicking] = useState(false);
  const [chosen, setChosen] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (legacy.length === 0) return null;
  const n = legacy.length;
  const projectId = projects.some((p) => p.id === chosen) ? chosen : projects[0]?.id ?? "";

  async function importAll() {
    if (!projectId) return;
    setBusy(true);
    setError(null);
    const failed: LegacyTask[] = [];
    let lastError = "";
    for (const t of legacy) {
      try {
        await create({
          project_id: projectId,
          title: t.title,
          ...(t.description ? { description: t.description } : {}),
          stage: legacyStage(t.lane),
        });
      } catch (e) {
        failed.push(t);
        lastError = String(e);
      }
    }
    setBusy(false);
    try {
      if (failed.length) localStorage.setItem(LEGACY_STORAGE_KEY, JSON.stringify(failed));
      else localStorage.removeItem(LEGACY_STORAGE_KEY);
    } catch {
      // armazenamento indisponível: nada a fazer
    }
    setLegacy(failed);
    if (failed.length) setError(`${failed.length} não importada(s): ${lastError}`);
  }

  return (
    <div className="legacy-banner" role="status">
      <span>{n === 1 ? "1 task local antiga" : `${n} tasks locais antigas`}</span>
      {projects.length > 0 && !picking && (
        <button type="button" className="frosted small-btn" onClick={() => setPicking(true)}>Importar</button>
      )}
      {projects.length > 0 && picking && (
        <>
          <select aria-label="Projeto para importar" value={projectId} onChange={(e) => setChosen(e.target.value)} disabled={busy}>
            {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
          <button type="button" className="small-btn" onClick={() => void importAll()} disabled={busy || !projectId}>
            {busy ? "Importando…" : "Confirmar importação"}
          </button>
        </>
      )}
      {error && <span className="error small">{error}</span>}
    </div>
  );
}
