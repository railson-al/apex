import { useEffect, useState } from "react";
import { Sidebar } from "./components/sidebar/Sidebar";
import { NavRail, type View } from "./components/sidebar/NavRail";
import { TasksPage } from "./components/tasks/TasksPage";
import { ThreadsPanel } from "./components/threads/ThreadsPanel";
import { RightPanel } from "./components/right-panel/RightPanel";
import { ConnectionBanner } from "./components/common/ConnectionBanner";
import { ConfirmHost } from "./components/common/ConfirmHost";
import { Footer } from "./components/footer/Footer";
import type { Selection } from "./lib/selection";
import { confirmDiscard } from "./lib/unsaved";
import { installTauriCloseGuard } from "./lib/closeGuard";
import { installActivity } from "./lib/activity";
import { useApi } from "./lib/api";
import { useAsync } from "./hooks/useAsync";
import { M, type Settings } from "./lib/protocol";
import { applyTheme } from "./lib/theme";
import { getPrefs } from "./lib/prefs";
import { onOpenSettings, type SettingsSection } from "./lib/settingsNav";
import { SettingsPage } from "./components/settings/SettingsPage";
import { OpenFileProvider } from "./lib/openFile";
import { EditorSplit } from "./components/right-panel/EditorSplit";
import { TitleBar } from "./components/common/TitleBar";

export default function App() {
  const api = useApi();
  // tema salvo no daemon (useAsync tenta de novo quando a conexão volta)
  const settings = useAsync(() => api.call<Settings>(M.SETTINGS_GET), [api]);
  const theme = settings.data?.theme;
  useEffect(() => { if (theme) applyTheme(theme); }, [theme]);
  const [sel, setSel] = useState<Selection | null>(null);
  // thread a abrir no painel central (ex.: criada pelo diálogo "Nova thread")
  const [focus, setFocus] = useState<{ id: string } | null>(null);
  const [panes, setPanes] = useState(loadPanes);
  useEffect(() => {
    try { localStorage.setItem(PANES_KEY, JSON.stringify(panes)); } catch { /* sem storage: só nesta sessão */ }
  }, [panes]);
  // seção do centro: Home (threads/editor) ou Tasks (página própria)
  const [view, setView] = useState<MainView>(loadView);
  useEffect(() => {
    try { localStorage.setItem(VIEW_KEY, view); } catch { /* sem storage: só nesta sessão */ }
  }, [view]);
  // Configurações cobre o centro sem desmontar o que está por baixo: rascunhos,
  // editor e terminal continuam como estavam ao voltar
  const [settingsAt, setSettingsAt] = useState<SettingsSection | null>(null);
  useEffect(() => onOpenSettings(setSettingsAt), []);
  const shown: View = settingsAt ? "settings" : view;
  const changeView = async (next: View) => {
    if (next === "settings") return setSettingsAt((s) => s ?? "general");
    setSettingsAt(null);
    if (next === view) return;
    // sair da Home desmonta o editor: pede confirmação se houver alterações não salvas
    if (view === "home" && !(await confirmDiscard())) return;
    setView(next);
  };
  // o painel de projetos pertence só à Home; em Tasks ele some (panes.left é preservado)
  const showPanel = shown === "home" && panes.left;
  // o painel direito (Git, Explorer, Terminal, PRs) também é da Home; fora dela fica escondido, não desmontado
  const showRight = shown === "home" && panes.right;
  // Ctrl+B (tecla física B, qualquer layout): expande/recolhe só o painel de projetos (o trilho fica).
  // Captura para valer também no editor; no terminal o Ctrl+B segue para o shell/tmux.
  // Fora da Home o atalho é ignorado (sem preventDefault), então chega ao alvo normalmente.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (shown !== "home" || !isToggleLeftKey(e)) return;
      if ((e.target as Element | null)?.closest?.(".term-host")) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) setPanes((p) => ({ ...p, left: !p.left }));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [shown]);
  useEffect(() => installActivity(api), [api]);
  useEffect(() => ("__TAURI_INTERNALS__" in window ? installTauriCloseGuard() : undefined), []);
  return (
    <>
    <ConnectionBanner />
    <ConfirmHost />
    <OpenFileProvider>
    <div className="app-shell">
    <TitleBar
      left={showPanel} right={showRight}
      leftDisabled={shown !== "home"} rightDisabled={shown !== "home"}
      onToggleLeft={() => setPanes((p) => ({ ...p, left: !p.left }))}
      onToggleRight={() => setPanes((p) => ({ ...p, right: !p.right }))}
    />
    <div className={`layout ${showPanel ? "" : "no-left"} ${showRight ? "" : "no-right"}`}>
      <NavRail view={shown} onView={(v) => void changeView(v)} />
      {view === "home" && (
        <Sidebar
          selection={sel}
          onSelect={async (next, threadId) => {
            if (next?.worktree !== sel?.worktree && view === "home" && !(await confirmDiscard())) return;
            setSel(next);
            setFocus(threadId ? { id: threadId } : null);
            // escolher projeto/thread no painel leva de volta à Home
            setView("home");
          }}
        />
      )}
      <main className="center">
        {settingsAt && (
          <SettingsPage
            section={settingsAt} onSection={setSettingsAt}
            onClose={() => {
              setSettingsAt(null);
              document.querySelector<HTMLElement>('.nav-rail [aria-label="Configurações"]')?.focus();
            }}
          />
        )}
        <div className="pane-slot" hidden={!!settingsAt}>
        {view === "tasks" ? (
          <div className="tasks-slot"><TasksPage /></div>
        ) : (
          <>
          <h1 className="sr-only">Início</h1>
          <EditorSplit root={sel?.worktree ?? null}>
            {sel ? <ThreadsPanel key={sel.worktree} selection={sel} focus={focus} /> : <Empty />}
          </EditorSplit>
          </>
        )}
        </div>
      </main>
      {/* escondido (não desmontado) para não perder a sessão do terminal */}
      <div className="pane-slot" hidden={!showRight}><RightPanel root={sel?.worktree ?? null} /></div>
    </div>
    <Footer />
    </div>
    </OpenFileProvider>
    </>
  );
}

const PANES_KEY = "apex.panes";
const VIEW_KEY = "apex.view";

type MainView = Exclude<View, "settings">;

function loadView(): MainView {
  const { startView } = getPrefs();
  if (startView !== "last") return startView;
  try {
    return localStorage.getItem(VIEW_KEY) === "tasks" ? "tasks" : "home";
  } catch {
    return "home";
  }
}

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
      <h2>Apex</h2>
      <p>Adicione um projeto e selecione uma worktree para começar.</p>
    </div>
  );
}
