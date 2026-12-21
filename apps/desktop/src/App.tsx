import { Suspense, lazy, useLayoutEffect, useState, useSyncExternalStore } from "react";
import { AppRootProvider } from "./components/AppRoot";
import { Toaster } from "./components/Toast";
import { DRAG, WindowControls } from "./components/WindowControls";
import { setLanguage, useT } from "./i18n";
import { useNav } from "./nav";
import { ThreadsScreen } from "./screens/threads/ThreadsScreen";
import { useSettings, useStoreStatus, getStore } from "./store";
import type { Theme } from "./types";

// Board, settings and the terminal are separate chunks: the threads screen is what opens first.
const BoardScreen = lazy(() => import("./screens/board/BoardScreen").then((m) => ({ default: m.BoardScreen })));
const SettingsScreen = lazy(() => import("./screens/settings/SettingsScreen").then((m) => ({ default: m.SettingsScreen })));

const DARK_QUERY = "(prefers-color-scheme: dark)";
const media = () => (typeof matchMedia === "function" ? matchMedia(DARK_QUERY) : null);
function useSystemDark(): boolean {
  return useSyncExternalStore(
    (cb) => {
      const m = media();
      m?.addEventListener("change", cb);
      return () => m?.removeEventListener("change", cb);
    },
    () => media()?.matches ?? false,
  );
}

export const isDark = (theme: Theme, systemDark: boolean): boolean => theme === "dark" || (theme === "system" && systemDark);

export function App() {
  const t = useT();
  const status = useStoreStatus();
  const settings = useSettings();
  const { screen } = useNav();
  const systemDark = useSystemDark();
  const [root, setRoot] = useState<HTMLElement | null>(null);

  useLayoutEffect(() => setLanguage(settings.language), [settings.language]);

  const className = [
    "fx app",
    isDark(settings.theme, systemDark) && "dark",
    settings.codeFont === "system" && "code-system",
    settings.textSize !== "normal" && `text-${settings.textSize}`,
  ].filter(Boolean).join(" ");

  return (
    <div ref={setRoot} className={className}>
      {/* Dialogs and the picker render inside the root element, so nothing renders until it exists. */}
      {root && (
        <AppRootProvider value={root}>
          {status === "error" ? (
            <div className="col" style={{ flex: 1 }}>
              <div className="winbar" {...DRAG}>
                <WindowControls side="left" />
                <span style={{ flex: 1, alignSelf: "stretch" }} {...DRAG} />
                <WindowControls side="right" />
              </div>
              <p role="alert" className="pretty" style={{ margin: 24 }}>{t("common.error", { message: getStore().error ?? "" })}</p>
            </div>
          ) : status === "ready" ? (
            <Suspense fallback={null}>
              {screen === "threads" && <ThreadsScreen />}
              {screen === "board" && <BoardScreen />}
              {screen === "settings" && <SettingsScreen />}
            </Suspense>
          ) : null}
          <Toaster />
        </AppRootProvider>
      )}
    </div>
  );
}
