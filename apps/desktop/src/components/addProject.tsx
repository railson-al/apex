import { isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { type ReactNode, useState } from "react";
import { api } from "../api";
import { t } from "../i18n";
import { reportError } from "../toast";
import type { Project } from "../types";
import { TrustDialog } from "./TrustDialog";

/** Asks for a folder: the system dialog in the app, a plain prompt in the browser demo. */
async function pickFolder(): Promise<string | null> {
  if (isTauri()) {
    const picked = await open({ directory: true, multiple: false });
    return typeof picked === "string" ? picked : null;
  }
  return window.prompt(t("threads.addProject.prompt"))?.trim() || null;
}

/**
 * The add-project flow: choose a folder, register it, then ask whether to trust it.
 * Render `dialog` somewhere in the screen. `onAdded` gets the project after the trust answer
 * (an untrusted project stays added; trust is asked again before an agent runs in it).
 */
export function useAddProject(onAdded: (project: Project) => void): { start: () => void; dialog: ReactNode } {
  const [asking, setAsking] = useState<Project | null>(null);
  const start = () => {
    void (async () => {
      const path = await pickFolder();
      if (!path) return;
      const project = await api.addProject(path);
      if (project.trusted) onAdded(project);
      else setAsking(project);
    })().catch(reportError);
  };
  const dialog = asking && (
    <TrustDialog
      project={asking}
      onDone={(trusted) => {
        onAdded({ ...asking, trusted });
        setAsking(null);
      }}
    />
  );
  return { start, dialog };
}
