import type { ReactNode } from "react";
import { Icon, type IconName } from "../common/Icon";
import { useSideTips } from "../common/SideTip";
import { AgentsStatus } from "./AgentsStatus";

export type View = "home" | "tasks" | "settings";

const NAV: { view: View; label: string; icon: IconName }[] = [
  { view: "home", label: "Início", icon: "home" },
  { view: "tasks", label: "Tarefas", icon: "tasks" },
];

/**
 * Sidebar única, presente em todas as telas: abas de seção no topo (só a aberta
 * mostra o nome), a árvore de projetos no meio (`children`) e, no pé, limites
 * das assinaturas, configurações e o que vier em `foot`.
 * `hidden` a recolhe sem desmontar (Ctrl+B).
 */
export function NavRail({ view, onView, hidden, children, foot }: {
  view: View; onView: (v: View) => void; hidden?: boolean; children?: ReactNode; foot?: ReactNode;
}) {
  const sideTips = useSideTips();

  return (
    <div className={`side ${view === "home" ? "" : "away"}`} hidden={hidden} {...sideTips.handlers}>
      <nav className="side-tabs" aria-label="Navegação principal">
        {NAV.map((item) => {
          const active = view === item.view;
          return (
            <button
              key={item.view}
              type="button"
              className={`side-tab ${active ? "active" : ""}`}
              aria-label={item.label}
              data-side-tip={active ? undefined : item.label}
              aria-current={active ? "page" : undefined}
              onClick={() => onView(item.view)}
            >
              <Icon name={item.icon} size={18} />
              {active && <span>{item.label}</span>}
            </button>
          );
        })}
      </nav>

      {children}

      <div className="side-foot">
        <div className="side-foot-row">
          <AgentsStatus compact />
          <button
            type="button"
            className="rail-icon"
            aria-label="Configurações"
            data-side-tip="Configurações"
            aria-haspopup="dialog"
            onClick={() => onView("settings")}
          >
            <Icon name="settings" size={18} />
          </button>
        </div>
        {foot}
      </div>

      {sideTips.tip}
    </div>
  );
}
