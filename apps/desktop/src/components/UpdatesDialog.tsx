import { useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { providerName } from "../i18n/describe";
import { useAccounts, usePrograms } from "../store";
import type { Provider, ProgramUpdate } from "../types";
import { Button } from "./Button";
import { Dialog } from "./Dialog";

type Run<T> = { state: "idle" } | { state: "running" } | { state: "done"; result: T } | { state: "error"; message: string };
const IDLE = { state: "idle" } as const;
const PROGRAMS = ["claude", "codex"] as const satisfies readonly Provider[];

const messageOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Runs `job` and keeps its state in `set`, unless the dialog closed meanwhile. */
function useRun<A extends unknown[], R>(job: (...args: A) => Promise<R>) {
  const [run, setRun] = useState<Run<R>>(IDLE);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const start = (...args: A) => {
    setRun({ state: "running" });
    job(...args).then(
      (result) => alive.current && setRun({ state: "done", result }),
      (e: unknown) => alive.current && setRun({ state: "error", message: messageOf(e) }),
    );
  };
  return [run, start] as const;
}

function ProgramRow({ provider }: { provider: Provider }) {
  const t = useT();
  const accounts = useAccounts();
  const program = usePrograms().find((p) => p.name === provider);
  const [run, start] = useRun(() => api.updateProgram(provider));
  const working = accounts.some((a) => a.provider === provider && a.inUse > 0);
  const installed = Boolean(program?.path);
  const running = run.state === "running";
  const name = t(`updates.program.${provider}`);
  return (
    <section className="upd-row" aria-label={name}>
      <div className="upd-txt">
        <h3 className="upd-name">{name}</h3>
        <span className="sub">
          {!installed ? t("updates.notInstalled") : program?.version ? t("updates.version", { version: program.version }) : t("updates.versionUnknown")}
        </span>
        <span className="sub">{t("updates.checkHint")}</span>
        {installed && working && <span className="sub upd-warn">{t("updates.busy", { provider: providerName(t, provider) })}</span>}
        <div role="status" aria-live="polite">
          {running && <span className="sub">{t("updates.running")}</span>}
          {run.state === "done" && <span className="upd-ok">{updateText(t, run.result)}</span>}
          {run.state === "error" && <span className="upd-err">{t("updates.failed", { message: run.message })}</span>}
        </div>
      </div>
      <Button compact disabled={!installed || working || running} onClick={() => start()}>{t("updates.check")}</Button>
    </section>
  );
}

function updateText(t: ReturnType<typeof useT>, r: ProgramUpdate): string {
  if (r.before !== null && r.after !== null) {
    return r.before === r.after ? t("updates.upToDate", { version: r.after }) : t("updates.updated", { from: r.before, to: r.after });
  }
  return t("updates.done");
}

/** Per program, the installed version and the official updater; and a button that asks the accounts for their models again. */
export function UpdatesDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const id = useId();
  const accounts = useAccounts();
  const [models, refresh] = useRun(async () => {
    const asked = accounts.filter((a) => a.state.type === "ready" || a.state.type === "limited").length;
    await api.refreshModels(null);
    return asked;
  });
  return (
    <Dialog onClose={onClose} labelledBy={id} wide>
      <h2 id={id} className="h-dlg">{t("updates.title")}</h2>
      <p className="sub pretty" style={{ margin: 0 }}>{t("updates.hint")}</p>
      <div className="upd-list">
        {PROGRAMS.map((p) => (
          <ProgramRow key={p} provider={p} />
        ))}
        <section className="upd-row" aria-label={t("updates.models")}>
          <div className="upd-txt">
            <h3 className="upd-name">{t("updates.models")}</h3>
            <span className="sub">{t("updates.modelsHint")}</span>
            <div role="status" aria-live="polite">
              {models.state === "running" && <span className="sub">{t("updates.modelsRunning")}</span>}
              {models.state === "done" && (
                <span className="upd-ok">{models.result === 0 ? t("updates.modelsNone") : t("updates.modelsDone", { count: models.result })}</span>
              )}
              {models.state === "error" && <span className="upd-err">{t("updates.modelsFailed", { message: models.message })}</span>}
            </div>
          </div>
          <Button compact disabled={models.state === "running"} onClick={() => refresh()}>{t("updates.models")}</Button>
        </section>
      </div>
      <div className="dlg-actions">
        <Button onClick={onClose}>{t("common.close")}</Button>
      </div>
    </Dialog>
  );
}
