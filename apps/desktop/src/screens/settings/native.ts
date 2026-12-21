import { isTauri } from "@tauri-apps/api/core";
import { api } from "../../api";
import { t } from "../../i18n";

// Everything that needs the desktop shell lives here, so the screens (and their tests) stay plain.
const needApp = () => {
  if (!isTauri()) throw new Error(t("settings.onlyInApp"));
};

export async function pickFile(): Promise<string | null> {
  needApp();
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ multiple: false, directory: false });
  return typeof picked === "string" ? picked : null;
}

export async function pickSavePath(defaultPath: string): Promise<string | null> {
  needApp();
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({ defaultPath });
}

export async function appVersion(): Promise<string> {
  if (!isTauri()) return "0.1.0";
  const { getVersion } = await import("@tauri-apps/api/app");
  return getVersion();
}

/** Opens the folder the shell writes its logs to (the shell knows where it is). */
export async function openLogsFolder(): Promise<void> {
  needApp();
  await api.openLogsDir();
}
