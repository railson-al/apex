import { api } from "../../api";
import { Select } from "../../components/Select";
import { useT } from "../../i18n";
import { useSettings } from "../../store";
import { reportError } from "../../toast";
import type { CodeFont, Language, Permission, Settings, TextSize, Theme, WorkspaceMode, WorktreeBase } from "../../types";
import { PERMISSIONS } from "../threads/Composer";
import { PageHead, SetRow } from "./SetRow";

const Mini = ({ tone, half }: { tone: "light" | "dark"; half?: boolean }) => (
  <span className={`mini ${tone}${half ? " half" : ""}`}>
    <span className="s"><span /><span /><span /></span>
    <span className="p"><span /><span /><span /><span /></span>
  </span>
);

export function AppearanceTab() {
  const t = useT();
  const settings = useSettings();
  const set = (patch: Partial<Settings>) => void api.updateSettings({ ...settings, ...patch }).catch(reportError);
  const themes: { id: Theme; label: string }[] = [
    { id: "light", label: t("settings.appearance.light") },
    { id: "dark", label: t("settings.appearance.dark") },
    { id: "system", label: t("settings.appearance.system") },
  ];
  return (
    <>
      <PageHead title={t("settings.tab.appearance")} subtitle={t("settings.appearance.subtitle")} />
      <section className="col" style={{ gap: 14 }}>
        <h2 className="h-group">{t("settings.appearance.theme")}</h2>
        <div className="themes">
          {themes.map((x) => (
            <button key={x.id} type="button" className="theme" aria-pressed={settings.theme === x.id} onClick={() => set({ theme: x.id })}>
              <span className="prev" aria-hidden="true">
                <Mini tone={x.id === "dark" ? "dark" : "light"} />
                {x.id === "system" && <Mini tone="dark" half />}
              </span>
              <span className="lbl">{x.label}</span>
            </button>
          ))}
        </div>
      </section>
      <section>
        <h2 className="h-group">{t("settings.appearance.text")}</h2>
        <SetRow label={t("settings.appearance.textSize")} hint={t("settings.appearance.textSizeHint")}>
          <Select width={150} aria-label={t("settings.appearance.textSize")} value={settings.textSize} options={[
            { value: "normal", label: t("settings.appearance.normal") }, { value: "large", label: t("settings.appearance.large") }, { value: "small", label: t("settings.appearance.small") },
          ] satisfies { value: TextSize; label: string }[]} onChange={(textSize) => set({ textSize })} />
        </SetRow>
        <SetRow label={t("settings.appearance.codeFont")} hint={t("settings.appearance.codeFontHint")}>
          <Select width={180} aria-label={t("settings.appearance.codeFont")} value={settings.codeFont} options={[
            { value: "geist_mono", label: t("settings.appearance.geistMono") }, { value: "system", label: t("settings.appearance.systemFont") },
          ] satisfies { value: CodeFont; label: string }[]} onChange={(codeFont) => set({ codeFont })} />
        </SetRow>
        <SetRow label={t("settings.appearance.notify")} hint={t("settings.appearance.notifyHint")}>
          <input type="checkbox" className="chk" aria-label={t("settings.appearance.notify")} checked={settings.notify} onChange={(e) => set({ notify: e.target.checked })} />
        </SetRow>
        <SetRow label={t("settings.appearance.language")} hint={t("settings.appearance.languageHint")}>
          <Select width={180} aria-label={t("settings.appearance.language")} value={settings.language} options={[
            { value: "system", label: t("settings.appearance.langSystem") }, { value: "pt-BR", label: t("settings.appearance.langPt") }, { value: "en", label: t("settings.appearance.langEn") },
          ] satisfies { value: Language; label: string }[]} onChange={(language) => set({ language })} />
        </SetRow>
      </section>
      <section>
        <h2 className="h-group">{t("settings.appearance.agents")}</h2>
        <SetRow label={t("settings.appearance.permission")} hint={t("settings.appearance.permissionHint")}>
          <Select width={190} aria-label={t("settings.appearance.permission")} value={settings.defaultPermission} options={PERMISSIONS.map((value) => ({ value, label: t(`permission.${value}`) })) satisfies { value: Permission; label: string }[]} onChange={(defaultPermission) => set({ defaultPermission })} />
        </SetRow>
        <SetRow label={t("settings.workspace.mode")} hint={t("settings.workspace.modeHint")}>
          <Select width={190} aria-label={t("settings.workspace.mode")} value={settings.newThreadWorkspace} options={[
            { value: "current", label: t("workspace.current") }, { value: "worktree", label: t("workspace.worktree") },
          ] satisfies { value: WorkspaceMode; label: string }[]} onChange={(newThreadWorkspace) => set({ newThreadWorkspace })} />
        </SetRow>
        <SetRow label={t("settings.workspace.base")} hint={t("settings.workspace.baseHint")}>
          <Select width={250} aria-label={t("settings.workspace.base")} value={settings.worktreeBase} options={[
            { value: "remote_default", label: t("settings.workspace.remote") }, { value: "local_default", label: t("settings.workspace.local") },
          ] satisfies { value: WorktreeBase; label: string }[]} onChange={(worktreeBase) => set({ worktreeBase })} />
        </SetRow>
      </section>
    </>
  );
}
