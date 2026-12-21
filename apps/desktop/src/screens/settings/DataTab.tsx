import { useCallback, useEffect, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { Select } from "../../components/Select";
import { useLocale, useT } from "../../i18n";
import { formatBytes } from "../../i18n/format";
import { useProjects, useSettings } from "../../store";
import { reportError, showToast } from "../../toast";
import type { DataUsage, KeepDone } from "../../types";
import { pickSavePath } from "./native";
import { PageHead, SetRow } from "./SetRow";

const ZERO: DataUsage = { conversations: 0, logs: 0, mergedWorktrees: 0 };

export function DataTab() {
  const t = useT();
  const locale = useLocale();
  const settings = useSettings();
  const projects = useProjects();
  const [usage, setUsage] = useState<DataUsage>(ZERO);
  const [deleting, setDeleting] = useState(false);

  const load = useCallback(() => void api.dataUsage().then(setUsage, reportError), []);
  useEffect(load, [load]);

  const total = usage.conversations + usage.logs + usage.mergedWorktrees;
  const gb = (n: number) =>
    n < 1e8 ? formatBytes(locale, n) : new Intl.NumberFormat(locale, { style: "unit", unit: "gigabyte", unitDisplay: "short", minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(n / 1e9);
  const share = (n: number) => `${total ? (n / total) * 100 : 0}%`;
  const rows = [
    { color: "var(--c1)", name: t("settings.data.conversations"), note: t("settings.data.conversationsNote", { count: projects.length }), size: usage.conversations },
    { color: "var(--c3)", name: t("settings.data.logs"), note: t("settings.data.logsNote"), size: usage.logs },
    { color: "var(--acc)", name: t("settings.data.worktrees"), note: usage.mergedWorktrees ? t("settings.data.worktreesNote") : t("settings.data.nothing"), size: usage.mergedWorktrees, clean: usage.mergedWorktrees > 0 },
  ];

  const exportAll = async () => {
    const path = await pickSavePath("apex-export.json");
    if (!path) return;
    await api.exportData(path);
    showToast(t("settings.data.exported"));
  };

  return (
    <>
      <PageHead title={t("settings.tab.data")} subtitle={t("settings.data.subtitle")} />
      <section className="col" style={{ gap: 14 }}>
        <div className="usage-total"><strong>{gb(total)}</strong><span className="mute">{t("settings.data.inUse")}</span></div>
        <div className="usage-bar" role="img" aria-label={t("settings.data.bar")}>
          <div style={{ width: share(usage.conversations), background: "var(--c1)" }} />
          <div style={{ width: share(usage.logs), background: "var(--c3)" }} />
          <div style={{ width: share(usage.mergedWorktrees), background: "var(--acc)" }} />
        </div>
      </section>
      <section style={{ borderTop: "1px solid var(--line)" }}>
        {rows.map((r) => (
          <div key={r.name} className="usage-row">
            <span className="dot" style={{ background: r.color }} />
            <span className="txt"><span className="lbl">{r.name}</span><span className="sub">{r.note}</span></span>
            <span className="num">{gb(r.size)}</span>
            <span className="act">{r.clean && <Button onClick={() => void api.cleanWorktrees().then(load, reportError)}>{t("settings.data.clean")}</Button>}</span>
          </div>
        ))}
      </section>
      <section>
        <SetRow label={t("settings.data.keep")} hint={t("settings.data.keepHint")}>
          <Select width={170} aria-label={t("settings.data.keep")} value={settings.keepDone} options={[
            { value: "forever", label: t("settings.data.keepForever") }, { value: "days90", label: t("settings.data.keepDays90") }, { value: "days30", label: t("settings.data.keepDays30") },
          ] satisfies { value: KeepDone; label: string }[]} onChange={(keepDone) => void api.updateSettings({ ...settings, keepDone }).catch(reportError)} />
        </SetRow>
        <SetRow label={t("settings.data.export")} hint={t("settings.data.exportHint")}>
          <Button onClick={() => void exportAll().catch(reportError)}>{t("settings.data.exportAction")}</Button>
        </SetRow>
        <SetRow label={t("settings.data.delete")} hint={t("settings.data.deleteHint")}>
          <Button className="btn-danger" onClick={() => setDeleting(true)}>{t("settings.data.deleteAction")}</Button>
        </SetRow>
      </section>
      {deleting && (
        <Dialog onClose={() => setDeleting(false)} labelledBy="cfg-del">
          <h2 id="cfg-del" className="h-dlg">{t("settings.data.deleteTitle")}</h2>
          <p style={{ margin: 0 }} className="pretty">{t("settings.data.deleteText")}</p>
          <div className="dlg-actions">
            <Button onClick={() => setDeleting(false)}>{t("common.cancel")}</Button>
            <Button variant="solid" className="danger" onClick={() => api.deleteAllData().then(() => { setDeleting(false); load(); }, reportError)}>{t("settings.data.deleteConfirm")}</Button>
          </div>
        </Dialog>
      )}
    </>
  );
}
