import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { demoParams } from "../demoParams";
import { useT } from "../i18n";
import { Icon } from "./Icon";

/** Spread on a title bar and on its non-interactive children so the window can be dragged by them. */
export const DRAG = { "data-tauri-drag-region": "" } as const;

export type OsFamily = "linux" | "windows" | "mac";
export function osFamily(ua = navigator.userAgent): OsFamily {
  if (!isTauri() && demoParams.os) return demoParams.os;
  return /Mac/i.test(ua) ? "mac" : /Windows/i.test(ua) ? "windows" : "linux";
}

type Action = "minimize" | "toggleMaximize" | "close";
function run(action: Action) {
  if (isTauri()) void getCurrentWindow()[action]();
}

/**
 * Window buttons. `side="right"` draws minimize, maximize and close on Linux and Windows;
 * `side="left"` draws the three dots on macOS. Each screen places both; the wrong one renders nothing.
 * Outside Tauri the buttons are drawn but do nothing.
 */
export function WindowControls({ side }: { side: "left" | "right" }) {
  const t = useT();
  const mac = osFamily() === "mac";
  if (side === "left") {
    return mac ? (
      <div className="mac-dots" {...DRAG}>
        <button type="button" aria-label={t("common.close")} onClick={() => run("close")} />
        <button type="button" aria-label={t("common.minimize")} onClick={() => run("minimize")} />
        <button type="button" aria-label={t("common.maximize")} onClick={() => run("toggleMaximize")} />
      </div>
    ) : null;
  }
  if (mac) return null;
  return (
    <div className="wc-group">
      <button type="button" className="wc" aria-label={t("common.minimize")} onClick={() => run("minimize")}><Icon name="minimize" size={16} /></button>
      <button type="button" className="wc" aria-label={t("common.maximize")} onClick={() => run("toggleMaximize")}><Icon name="maximize" size={16} /></button>
      <button type="button" className="wc" aria-label={t("common.close")} onClick={() => run("close")}><Icon name="close" size={16} /></button>
    </div>
  );
}
