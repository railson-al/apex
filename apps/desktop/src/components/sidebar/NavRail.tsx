import { Icon, type IconName } from "../common/Icon";
import { useSideTips } from "../common/SideTip";
import { AgentsStatus } from "./AgentsStatus";

export type View = "home" | "tasks" | "settings";

const NAV: { view: View; label: string; icon: IconName }[] = [
  { view: "home", label: "Início", icon: "home" },
  { view: "tasks", label: "Tarefas", icon: "tasks" },
];

/**
 * Trilho de ícones à esquerda, sempre visível: seções de navegação no topo e
 * assinaturas (anéis de limite) + configurações embaixo. Independe do painel
 * de projetos, que pode ser recolhido (Ctrl+B) sem afetar o trilho.
 */
export function NavRail({ view, onView }: { view: View; onView: (v: View) => void }) {
  const sideTips = useSideTips();

  return (
    <nav className="nav-rail" aria-label="Navegação principal" {...sideTips.handlers}>
      <div className="nav-rail-top">
        {NAV.map((item) => {
          const active = view === item.view;
          return (
            <button
              key={item.view}
              type="button"
              className={`rail-icon ${active ? "active" : ""}`}
              aria-label={item.label}
              title={item.label}
              aria-current={active ? "page" : undefined}
              onClick={() => onView(item.view)}
            >
              <Icon name={item.icon} size={18} />
            </button>
          );
        })}
      </div>

      <div className="nav-rail-bottom">
        <AgentsStatus compact />
        <button
          type="button"
          className={`rail-icon ${view === "settings" ? "active" : ""}`}
          aria-label="Configurações"
          title="Configurações"
          aria-current={view === "settings" ? "page" : undefined}
          onClick={() => onView("settings")}
        >
          <Icon name="settings" size={17} />
        </button>
      </div>

      {sideTips.tip}
    </nav>
  );
}
