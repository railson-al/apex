import { useEffect, useState } from "react";
import { Icon, type IconName } from "../common/Icon";
import { GitPane } from "./GitPane";
import { ExplorerPane } from "./ExplorerPane";
import { TerminalPane } from "./TerminalPane";
import { PrsPane } from "./PrsPane";

type Tab = "git" | "explorer" | "terminal" | "prs";

const TABS: { id: Tab; label: string; icon: IconName }[] = [
  { id: "git", label: "Git", icon: "git-branch" },
  { id: "explorer", label: "Explorer", icon: "files" },
  { id: "terminal", label: "Terminal", icon: "terminal" },
  { id: "prs", label: "Pull requests", icon: "git-pr" },
];

export function RightPanel({ root }: { root: string | null }) {
  const [tab, setTab] = useState<Tab>("git");
  // O terminal fica montado (só escondido) depois da 1ª visita, para não perder a sessão.
  const [termMounted, setTermMounted] = useState(false);
  useEffect(() => { if (tab === "terminal") setTermMounted(true); }, [tab]);

  return (
    <aside className="right">
      <nav className="rail" role="tablist" aria-label="Painel lateral">
        {TABS.map((t) => (
          <button
            key={t.id} role="tab" aria-selected={tab === t.id} aria-label={t.label} data-tip={t.label}
            className={`rail-btn ${tab === t.id ? "active" : ""}`} onClick={() => setTab(t.id)}
          >
            <Icon name={t.icon} size={17} />
          </button>
        ))}
      </nav>
      {!root ? (
        <div className="empty"><p>Selecione uma worktree.</p></div>
      ) : (
        <div className="right-body">
          {tab === "git" && <GitPane key={root} root={root} />}
          {tab === "explorer" && <ExplorerPane key={root} root={root} />}
          {tab === "prs" && <PrsPane key={root} root={root} />}
          {(tab === "terminal" || termMounted) && (
            <div className="tab-pane" hidden={tab !== "terminal"}>
              <TerminalPane key={root} root={root} active={tab === "terminal"} />
            </div>
          )}
        </div>
      )}
    </aside>
  );
}
