import { useEffect, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { osFamily } from "../../components/WindowControls";
import { useT } from "../../i18n";
import { usePrograms, useSettings } from "../../store";
import { reportError } from "../../toast";
import type { ProgramStatus } from "../../types";
import { appVersion, openLogsFolder, pickFile } from "./native";
import { PageHead, SetRow } from "./SetRow";

export function AboutTab() {
  const t = useT();
  const programs = usePrograms();
  const settings = useSettings();
  const [version, setVersion] = useState("");
  useEffect(() => void appVersion().then(setVersion), []);

  const setPath = (name: string, path: string | null) => {
    const { [name]: _drop, ...rest } = settings.programPaths;
    void api.updateSettings({ ...settings, programPaths: path ? { ...rest, [name]: path } : rest }).catch(reportError);
  };
  const choose = (p: ProgramStatus) => void pickFile().then((path) => path && setPath(p.name, path), reportError);

  return (
    <>
      <PageHead title={t("settings.tab.about")} subtitle={t("settings.about.subtitle", { version })} />
      <section style={{ borderTop: "1px solid var(--line)" }}>
        <SetRow label={t("settings.about.updates")} hint={t("settings.about.updatesHint")}><span className="sub">{t("settings.about.updatesNone")}</span></SetRow>
        <SetRow label={t("settings.about.system")} hint={t(`settings.about.os.${osFamily()}`)} />
        <SetRow label={t("settings.about.logs")} hint={t("settings.about.logsHint")}>
          <Button onClick={() => void openLogsFolder().catch(reportError)}>{t("settings.about.logsOpen")}</Button>
        </SetRow>
        <SetRow label={t("settings.about.licenses")} hint={t("settings.about.licensesHint")}><span className="sub">{t("settings.about.licensesNone")}</span></SetRow>
      </section>
      <section>
        <h2 className="h-group">{t("settings.about.programs")}</h2>
        <p className="sub pretty" style={{ margin: "2px 0 0" }}>{t("settings.about.programsHint")}</p>
        {programs.map((p) => (
          <SetRow
            key={p.name}
            label={p.name}
            hint={p.path ? (p.version ? t("settings.about.programFound", { path: p.path, version: p.version }) : t("settings.about.programFoundNoVersion", { path: p.path })) : t("settings.about.programMissing")}
          >
            {p.path === null && <Button onClick={() => choose(p)}>{t("settings.about.programPick")}</Button>}
            {settings.programPaths[p.name] && <Button quiet onClick={() => setPath(p.name, null)}>{t("settings.about.programClear")}</Button>}
          </SetRow>
        ))}
      </section>
    </>
  );
}
