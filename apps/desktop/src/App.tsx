import { useEffect, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { ThreadsPanel } from "./components/ThreadsPanel";
import { RightPanel } from "./components/RightPanel";
import { ConnectionBanner } from "./components/ConnectionBanner";
import type { Project } from "./lib/protocol";
import { confirmDiscard } from "./lib/unsaved";
import { installTauriCloseGuard } from "./lib/closeGuard";

export interface Selection { project: Project; worktree: string }

export default function App() {
  const [sel, setSel] = useState<Selection | null>(null);
  useEffect(() => ("__TAURI_INTERNALS__" in window ? installTauriCloseGuard() : undefined), []);
  return (
    <>
    <ConnectionBanner />
    <div className="layout">
      <Sidebar
        selection={sel}
        onSelect={(next) => {
          if (next?.worktree === sel?.worktree) return setSel(next);
          if (confirmDiscard("Há alterações não salvas no editor desta worktree. Descartar?")) setSel(next);
        }}
      />
      <main className="center">
        {sel ? <ThreadsPanel key={sel.worktree} selection={sel} /> : <Empty />}
      </main>
      <RightPanel root={sel?.worktree ?? null} />
    </div>
    </>
  );
}

function Empty() {
  return (
    <div className="empty">
      <h2>Asaf</h2>
      <p>Adicione um projeto e selecione uma worktree para começar.</p>
    </div>
  );
}
