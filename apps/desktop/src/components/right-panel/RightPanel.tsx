import { Suspense, lazy, useEffect, useState, type KeyboardEvent } from "react";
import { Icon, type IconName } from "../common/Icon";
import { GitPane } from "./GitPane";
import { ExplorerPane } from "./ExplorerPane";
import { PrsPane } from "./PrsPane";

// xterm só é baixado quando o terminal é aberto
const TerminalPane = lazy(() => import("./TerminalPane").then((m) => ({ default: m.TerminalPane })));

type Tab = "git" | "explorer" | "terminal" | "prs";

const TABS: { id: Tab; label: string; icon: IconName }[] = [
  { id: "git", label: "Git", icon: "git-branch" },
  { id: "explorer", label: "Arquivos", icon: "files" },
  { id: "terminal", label: "Terminal", icon: "terminal" },
  { id: "prs", label: "Pull requests", icon: "git-pr" },
];

/** Setas movem o foco entre as abas; Enter/Espaço ativam (abrir o terminal rouba o foco). */
function onTabKey(e: KeyboardEvent<HTMLElement>) {
  const tabs = Array.from(e.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]'));
  const i = tabs.indexOf(document.activeElement as HTMLElement);
  const to = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
  if (i < 0 || to === undefined) return;
  e.preventDefault();
  tabs[(to + tabs.length) % tabs.length].focus();
}

export function RightPanel({ root }: { root: string | null }) {
  const [tab, setTab] = useState<Tab>("git");
  // O terminal fica montado (só escondido) depois da 1ª visita, para não perder a sessão.
  const [termMounted, setTermMounted] = useState(false);
  useEffect(() => { if (tab === "terminal") setTermMounted(true); }, [tab]);

  return (
    <aside className="right">
      <div className="rail" role="tablist" aria-label="Painel lateral" onKeyDown={onTabKey}>
        {TABS.map((t) => (
          <button
            key={t.id} id={`right-tab-${t.id}`} role="tab" aria-selected={tab === t.id} aria-controls="right-tabpanel" tabIndex={tab === t.id ? 0 : -1} aria-label={t.label} data-tip={tab === t.id ? undefined : t.label}
            className={`rail-btn ${tab === t.id ? "active" : ""}`} onClick={() => setTab(t.id)}
          >
            <Icon name={t.icon} size={18} />
            {tab === t.id && <span>{t.label}</span>}
          </button>
        ))}
      </div>
      <div className="right-body" id="right-tabpanel" role="tabpanel" aria-labelledby={`right-tab-${tab}`}>
        {!root ? <div className="empty"><p>Selecione uma worktree.</p></div> : (
        <>
          {tab === "git" && <GitPane key={root} root={root} />}
          {tab === "explorer" && <ExplorerPane key={root} root={root} />}
          {tab === "prs" && <PrsPane key={root} root={root} />}
          {(tab === "terminal" || termMounted) && (
            <div className="tab-pane" hidden={tab !== "terminal"}>
              <Suspense fallback={<p className="pane-empty">Carregando…</p>}>
                <TerminalPane key={root} root={root} active={tab === "terminal"} />
              </Suspense>
            </div>
          )}
        </>
        )}
      </div>
    </aside>
  );
}
