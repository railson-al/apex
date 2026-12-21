import { isTauri } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { reportError } from "../../toast";

/** Only http and https leave the app: anything else (javascript:, file:, data:) is never a link. */
export function isWebUrl(url: string): boolean {
  try {
    const { protocol } = new URL(url);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

/** Opens a web address in the system browser through the opener plugin. */
export function openExternal(url: string): void {
  if (!isWebUrl(url)) return;
  if (isTauri()) void openUrl(url).catch(reportError);
  else window.open(url, "_blank", "noopener,noreferrer");
}
