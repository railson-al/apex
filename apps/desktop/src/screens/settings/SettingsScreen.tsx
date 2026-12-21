import { Icon, type IconName } from "../../components/Icon";
import { ColumnButton, SideColumn, useSideColumn } from "../../components/SideColumn";
import { WindowControls } from "../../components/WindowControls";
import { useT } from "../../i18n";
import type { Key } from "../../i18n";
import { type SettingsTab, nav, useNav } from "../../nav";
import { AboutTab } from "./AboutTab";
import { AppearanceTab } from "./AppearanceTab";
import { DataTab } from "./DataTab";
import { ProvidersTab } from "./ProvidersTab";
import { StagesTab } from "./StagesTab";
import "./settings.css";

const TABS: readonly { id: SettingsTab; icon: IconName; label: Key }[] = [
  { id: "providers", icon: "providers", label: "settings.tab.providers" },
  { id: "stages", icon: "stages", label: "settings.tab.stages" },
  { id: "data", icon: "data", label: "settings.tab.data" },
  { id: "appearance", icon: "appearance", label: "settings.tab.appearance" },
  { id: "about", icon: "info", label: "settings.tab.about" },
];

export function SettingsScreen() {
  const t = useT();
  const { settingsTab: tab } = useNav();
  // The page keeps 480px of its 824; the frame of the main area takes 10 more.
  const side = useSideColumn("settings.nav", { name: "settings", side: "left", default: 248, min: 200, max: 360, reserve: 490 });
  return (
    <>
      <SideColumn column={side}>
        <aside className="side cfg">
          <WindowControls side="left" />
          <div className="brand-only">{t("common.appName")}<ColumnButton column={side} action="hide" /></div>
          <button type="button" className="nav" onClick={() => nav.openThreads()}><Icon name="back" /><span>{t("settings.back")}</span></button>
          <nav className="nav-list" aria-label={t("common.settings")}>
            {TABS.map((x) => (
              <button key={x.id} type="button" className="nav lg" aria-current={tab === x.id ? "page" : undefined} onClick={() => nav.setSettingsTab(x.id)}>
                <Icon name={x.icon} /><span>{t(x.label)}</span>
              </button>
            ))}
          </nav>
        </aside>
      </SideColumn>
      <main className="main cfg-main">
        <div className="winbar">
          {side.collapsed && <WindowControls side="left" />}
          <ColumnButton column={side} action="show" />
          <WindowControls side="right" />
        </div>
        <div className="rol" style={{ flex: 1, minHeight: 0 }}>
          <div className="cfg-page">
            {tab === "providers" && <ProvidersTab />}
            {tab === "stages" && <StagesTab />}
            {tab === "data" && <DataTab />}
            {tab === "appearance" && <AppearanceTab />}
            {tab === "about" && <AboutTab />}
          </div>
        </div>
      </main>
    </>
  );
}
