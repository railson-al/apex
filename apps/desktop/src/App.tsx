import { useEffect, useState } from "react";
import { Sidebar } from "./components/sidebar/Sidebar";
import { ThreadsPanel } from "./components/threads/ThreadsPanel";
import { RightPanel } from "./components/right-panel/RightPanel";
import { ConnectionBanner } from "./components/common/ConnectionBanner";
import type { Selection } from "./lib/selection";
import { confirmDiscard } from "./lib/unsaved";
import { installTauriCloseGuard } from "./lib/closeGuard";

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
