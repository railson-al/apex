import { useEffect, useState } from "react";
import { Sidebar } from "./components/sidebar/Sidebar";
import { ThreadsPanel } from "./components/threads/ThreadsPanel";
import { RightPanel } from "./components/right-panel/RightPanel";
import { ConnectionBanner } from "./components/common/ConnectionBanner";
import { Footer } from "./components/footer/Footer";
import type { Selection } from "./lib/selection";
import { confirmDiscard } from "./lib/unsaved";
import { installTauriCloseGuard } from "./lib/closeGuard";
import { installActivity } from "./lib/activity";
import { useApi } from "./lib/api";
import { OpenFileProvider } from "./lib/openFile";
import { EditorSplit } from "./components/right-panel/EditorSplit";

export default function App() {
  const api = useApi();
  const [sel, setSel] = useState<Selection | null>(null);
  // thread a abrir no painel central (ex.: criada pelo diálogo "Nova thread")
  const [focus, setFocus] = useState<{ id: string } | null>(null);
  useEffect(() => installActivity(api), [api]);
  useEffect(() => ("__TAURI_INTERNALS__" in window ? installTauriCloseGuard() : undefined), []);
  return (
    <>
    <ConnectionBanner />
    <OpenFileProvider>
    <div className="app-shell">
    <div className="layout">
      <Sidebar
        selection={sel}
        onSelect={(next, threadId) => {
          if (next?.worktree !== sel?.worktree && !confirmDiscard("Há alterações não salvas no editor desta worktree. Descartar?")) return;
          setSel(next);
          setFocus(threadId ? { id: threadId } : null);
        }}
      />
      <main className="center">
        <EditorSplit root={sel?.worktree ?? null}>
          {sel ? <ThreadsPanel key={sel.worktree} selection={sel} focus={focus} /> : <Empty />}
        </EditorSplit>
      </main>
      <RightPanel root={sel?.worktree ?? null} />
    </div>
    <Footer />
    </div>
    </OpenFileProvider>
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
