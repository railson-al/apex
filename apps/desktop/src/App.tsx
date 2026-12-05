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
import { TitleBar } from "./components/common/TitleBar";

export default function App() {
  const api = useApi();
  const [sel, setSel] = useState<Selection | null>(null);
  // thread a abrir no painel central (ex.: criada pelo diálogo "Nova thread")
  const [focus, setFocus] = useState<{ id: string } | null>(null);
  const [panes, setPanes] = useState(loadPanes);
  useEffect(() => {
    try { localStorage.setItem(PANES_KEY, JSON.stringify(panes)); } catch { /* sem storage: só nesta sessão */ }
  }, [panes]);
  // Ctrl+B (tecla física B, qualquer layout): expande/recolhe a barra esquerda.
  // Captura para valer também no editor; no terminal o Ctrl+B segue para o shell/tmux.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!isToggleLeftKey(e)) return;
      if ((e.target as Element | null)?.closest?.(".term-host")) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) setPanes((p) => ({ ...p, left: !p.left }));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => installActivity(api), [api]);
  useEffect(() => ("__TAURI_INTERNALS__" in window ? installTauriCloseGuard() : undefined), []);
  return (
    <>
    <ConnectionBanner />
    <OpenFileProvider>
    <div className="app-shell">
    <TitleBar
      left={panes.left} right={panes.right}
      onToggleLeft={() => setPanes((p) => ({ ...p, left: !p.left }))}
      onToggleRight={() => setPanes((p) => ({ ...p, right: !p.right }))}
    />
    <div className={`layout ${panes.left ? "" : "no-left"} ${panes.right ? "" : "no-right"}`}>
      <Sidebar
        compact={!panes.left}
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
      {/* escondido (não desmontado) para não perder a sessão do terminal */}
      <div className="pane-slot" hidden={!panes.right}><RightPanel root={sel?.worktree ?? null} /></div>
    </div>
    <Footer />
    </div>
    </OpenFileProvider>
    </>
  );
}

const PANES_KEY = "asaf.panes";

/** Ctrl+B pela posição da tecla (`code`), não pelo caractere. */
export function isToggleLeftKey(e: Pick<KeyboardEvent, "ctrlKey" | "shiftKey" | "altKey" | "metaKey" | "code">) {
  return e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && e.code === "KeyB";
}

/** Barras laterais visíveis (lembradas entre sessões). */
function loadPanes(): { left: boolean; right: boolean } {
  try {
    const v = JSON.parse(localStorage.getItem(PANES_KEY) ?? "{}");
    return { left: v.left !== false, right: v.right !== false };
  } catch {
    return { left: true, right: true };
  }
}

function Empty() {
  return (
    <div className="empty">
      <h2>Asaf</h2>
      <p>Adicione um projeto e selecione uma worktree para começar.</p>
    </div>
  );
}
