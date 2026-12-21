import { useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { AccountMark } from "../../components/AccountMark";
import { ModelPicker, selectionAccount, selectionLabel } from "../../components/ModelPicker";
import { Select } from "../../components/Select";
import { TrustDialog } from "../../components/TrustDialog";
import { useT } from "../../i18n";
import { accountName, providerName } from "../../i18n/describe";
import { nav } from "../../nav";
import { useAccounts, useBoard, useProjectBoards, useProjects } from "../../store";
import { reportError } from "../../toast";
import type { AgentStage, BoardConfig, Selection } from "../../types";
import { AGENT_STAGES } from "../board/boardLogic";
import { PageHead, SetRow } from "./SetRow";

const ROUNDS = [1, 2, 3, 5];
type Picking = { stage: AgentStage; reserve: boolean; anchor: HTMLElement };

export function StagesTab() {
  const t = useT();
  const accounts = useAccounts();
  const projects = useProjects();
  const board = useBoard();
  const projectBoards = useProjectBoards();
  const [projectId, setProjectId] = useState<string | null>(null);
  const [picking, setPicking] = useState<Picking | null>(null);
  const [removing, setRemoving] = useState(false);
  const [trusting, setTrusting] = useState(false);

  const project = projects.find((p) => p.id === projectId) ?? null;
  const own = project ? projectBoards[project.id] : undefined;
  const cfg: BoardConfig | null = own ?? board;
  const save = (next: BoardConfig) => void api.updateBoard(project?.id ?? null, next).catch(reportError);

  const setSelection = (stage: AgentStage, reserve: boolean, value: Selection | null) => {
    if (!cfg) return;
    const cur = cfg.stages[stage];
    const base = cur ?? (value && !reserve ? { selection: value, reserve: null } : null);
    if (!base) return;
    save({ ...cfg, stages: { ...cfg.stages, [stage]: reserve ? { ...base, reserve: value } : { ...base, selection: value ?? base.selection } } });
  };

  const allowed = project?.allowedAccounts ?? null;
  const toggleAccount = (id: string, on: boolean) => {
    if (!project) return;
    const ids = accounts.map((a) => a.id);
    const current = allowed ?? ids;
    const next = on ? [...current, id] : current.filter((x) => x !== id);
    // Every account ticked means "no restriction", so accounts connected later are allowed too.
    void api.setAllowedAccounts(project.id, ids.every((x) => next.includes(x)) ? null : next).catch(reportError);
  };

  const rounds = cfg ? [...new Set([...ROUNDS, cfg.maxRounds])].sort((a, b) => a - b) : ROUNDS;

  return (
    <>
      <PageHead title={t("settings.tab.stages")} subtitle={t("settings.stages.subtitle")} />
      <div className="pick-top">
        <label className="pick-top">
          <span className="lbl">{t("settings.stages.project")}</span>
          <select className="input" style={{ width: 220, flex: "none" }} value={projectId ?? ""} onChange={(e) => setProjectId(e.target.value || null)}>
            <option value="">{t("board.filter.all")}</option>
            {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </label>
        {project && <span className="sub">{own ? t("settings.stages.own") : t("settings.stages.inherits")}</span>}
        {project && own && <Button compact onClick={() => void api.updateBoard(project.id, null).catch(reportError)}>{t("settings.stages.useDefault")}</Button>}
      </div>

      {!cfg ? (
        <section className="bd-sec" style={{ alignItems: "flex-start" }}>
          <p style={{ margin: 0 }}>{t("settings.stages.noBoard")}</p>
          <Button variant="solid" onClick={() => nav.setSettingsTab("providers")}>{t("settings.stages.connect")}</Button>
        </section>
      ) : (
        <>
          <section style={{ overflowX: "auto" }}>
            <div style={{ minWidth: 560 }}>
              <div className="stage-grid head"><span>{t("settings.stages.stage")}</span><span>{t("settings.stages.model")}</span><span>{t("settings.stages.reserve")}</span></div>
              {AGENT_STAGES.map((stage) => {
                const c = cfg.stages[stage];
                const chip = (reserve: boolean, sel: Selection | null) => {
                  const l = selectionLabel(t, accounts, sel);
                  const who = selectionAccount(t, accounts, sel);
                  const name = t(`stage.${stage}`);
                  return (
                    <button type="button" className="sel-btn two pick-two ghost" aria-haspopup="dialog" aria-label={t(reserve ? "picker.reserveOf" : "picker.modelOf", { name })} title={who.title || undefined} onClick={(e) => setPicking({ stage, reserve, anchor: e.currentTarget })}>
                      <span className="col"><span>{l.model}</span><span className="sub"><AccountMark color={who.color} />{l.extra}</span></span>
                      <span className="chev"><Icon name="chevronDown" size={16} /></span>
                    </button>
                  );
                };
                return (
                  <div key={stage} className="stage-grid">
                    <span className="txt"><span className="lbl">{t(`stage.${stage}`)}</span><span className="sub">{t(`settings.stages.${stage}`)}</span></span>
                    {chip(false, c?.selection ?? null)}
                    {chip(true, c?.reserve ?? null)}
                  </div>
                );
              })}
            </div>
          </section>
          <section>
            <h2 className="h-group">{t("settings.rules.title")}</h2>
            <SetRow label={t("settings.rules.approve")} hint={t("settings.rules.approveHint")}>
              <input type="checkbox" className="chk" aria-label={t("settings.rules.approve")} checked={cfg.approvePlan} onChange={(e) => save({ ...cfg, approvePlan: e.target.checked })} />
            </SetRow>
            <SetRow label={t("settings.rules.rounds")} hint={t("settings.rules.roundsHint")}>
              <Select width={150} aria-label={t("settings.rules.rounds")} value={String(cfg.maxRounds)} options={rounds.map((n) => ({ value: String(n), label: t("settings.rules.roundsOption", { count: n }) }))} onChange={(v) => save({ ...cfg, maxRounds: Number(v) })} />
            </SetRow>
            <SetRow label={t("settings.rules.pr")} hint={t("settings.rules.prHint")}>
              <Select width={190} aria-label={t("settings.rules.pr")} value={cfg.draftPr ? "draft" : "ready"} options={[{ value: "ready", label: t("settings.rules.prReady") }, { value: "draft", label: t("settings.rules.prDraft") }]} onChange={(v) => save({ ...cfg, draftPr: v === "draft" })} />
            </SetRow>
          </section>
        </>
      )}

      {project && (
        <>
          <section>
            <h2 className="h-group">{t("settings.allowed.title")}</h2>
            <p className="sub pretty" style={{ margin: "2px 0 0" }}>{t("settings.allowed.hint")}</p>
            {accounts.map((a) => {
              const on = allowed === null || allowed.includes(a.id);
              const last = on && accounts.filter((x) => allowed === null || allowed.includes(x.id)).length === 1;
              const label = `${providerName(t, a.provider)}, ${accountName(accounts, a)}`;
              return (
                <label key={a.id} className="set-row bd-check-row">
                  <span className="txt">
                    <span className="lbl"><AccountMark color={a.color} />{label}</span>
                    {a.email && <span className="sub ell" title={a.email}>{a.email}</span>}
                  </span>
                  <input type="checkbox" className="chk" aria-label={label} checked={on} disabled={last} onChange={(e) => toggleAccount(a.id, e.target.checked)} />
                </label>
              );
            })}
          </section>
          <section>
            <h2 className="h-group">{t("settings.project.title")}</h2>
            <SetRow label={t("settings.project.trust")} hint={project.trusted ? t("settings.project.trusted") : t("settings.project.untrusted")}>
              {!project.trusted && <Button onClick={() => setTrusting(true)}>{t("settings.project.trustAction")}</Button>}
            </SetRow>
            <SetRow label={t("settings.project.remove")} hint={t("settings.project.removeHint")}>
              <Button className="btn-danger" onClick={() => setRemoving(true)}>{t("settings.project.remove")}</Button>
            </SetRow>
          </section>
        </>
      )}

      {picking && (
        <ModelPicker
          title={t(picking.reserve ? "picker.reserveOf" : "picker.modelOf", { name: t(`stage.${picking.stage}`) })}
          note={t("picker.appliesNewTasks")}
          allowWait={picking.reserve}
          value={(picking.reserve ? cfg?.stages[picking.stage]?.reserve : cfg?.stages[picking.stage]?.selection) ?? null}
          accounts={accounts}
          anchor={picking.anchor}
          onChange={(v) => setSelection(picking.stage, picking.reserve, v)}
          onClose={() => setPicking(null)}
          onConnect={() => nav.setSettingsTab("providers")}
        />
      )}
      {trusting && project && <TrustDialog project={project} onDone={() => setTrusting(false)} />}
      {removing && project && (
        <Dialog onClose={() => setRemoving(false)} labelledBy="cfg-rm">
          <h2 id="cfg-rm" className="h-dlg">{t("settings.project.removeTitle", { project: project.name })}</h2>
          <p style={{ margin: 0 }} className="pretty">{t("settings.project.removeText")}</p>
          <div className="dlg-actions">
            <Button onClick={() => setRemoving(false)}>{t("common.cancel")}</Button>
            <Button variant="solid" className="danger" onClick={() => api.removeProject(project.id).then(() => { setRemoving(false); setProjectId(null); }, reportError)}>{t("settings.project.remove")}</Button>
          </div>
        </Dialog>
      )}
    </>
  );
}
