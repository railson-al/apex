import { useId, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { reportError } from "../toast";
import type { Project } from "../types";
import { Button } from "./Button";
import { Dialog } from "./Dialog";

type Props = {
  project: Project;
  /** `true` once the project is trusted; `false` when the user cancelled. */
  onDone: (trusted: boolean) => void;
};

/** Asked before an agent first runs in a project: its folder may carry hooks and MCP servers that run code. */
export function TrustDialog({ project, onDone }: Props) {
  const t = useT();
  const id = useId();
  const [busy, setBusy] = useState(false);
  const trust = () => {
    setBusy(true);
    api.trustProject(project.id).then(
      () => onDone(true),
      (e: unknown) => {
        setBusy(false);
        reportError(e);
      },
    );
  };
  return (
    <Dialog onClose={() => onDone(false)} labelledBy={id}>
      <h2 id={id} className="h-dlg">{t("threads.trust.title", { project: project.name })}</h2>
      <p style={{ margin: 0 }} className="pretty">{t("threads.trust.body")}</p>
      <p className="mono sub ell" style={{ margin: 0 }}>{project.path}</p>
      <div className="dlg-actions">
        <Button onClick={() => onDone(false)}>{t("common.cancel")}</Button>
        <Button variant="solid" disabled={busy} onClick={trust}>{t("threads.trust.confirm")}</Button>
      </div>
    </Dialog>
  );
}
