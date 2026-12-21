import { type FormEvent, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { Dropdown } from "../../components/Dropdown";
import { useAddProject } from "../../components/addProject";
import { Icon } from "../../components/Icon";
import { AccountMark } from "../../components/AccountMark";
import { ModelPicker, selectionAccount, selectionSummary } from "../../components/ModelPicker";
import { useT } from "../../i18n";
import { nav } from "../../nav";
import { useAccounts, useBoard, useProjectBoards, useProjects } from "../../store";
import { reportError } from "../../toast";
import type { AgentStage, Selection } from "../../types";
import { AGENT_STAGES, sameSelection, stageSelection } from "./boardLogic";

type Props = { projectId: string | null; onClose: () => void };

export function NewTaskDialog({ projectId, onClose }: Props) {
  const t = useT();
  const accounts = useAccounts();
  const projects = useProjects();
  const board = useBoard();
  const projectBoards = useProjectBoards();
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [project, setProject] = useState(projectId ?? projects[0]?.id ?? "");
  // Only what the user changed: the engine fills in the rest from the project's rules.
  const [chosen, setChosen] = useState<Partial<Record<AgentStage, Selection | null>>>({});
  const [picking, setPicking] = useState<{ stage: AgentStage; anchor: HTMLElement } | null>(null);
  const [busy, setBusy] = useState(false);
  const add = useAddProject((p) => { setProject(p.id); setChosen({}); });

  const cfg = projectBoards[project] ?? board;
  const valueFor = (s: AgentStage) => (s in chosen ? (chosen[s] ?? null) : stageSelection(cfg, s));
  const valid = title.trim() !== "" && project !== "" && !busy;

  const create = (queue: boolean) => {
    if (!valid) return;
    const stageModels: Partial<Record<AgentStage, Selection>> = {};
    for (const s of AGENT_STAGES) {
      const v = valueFor(s);
      if (v && !sameSelection(v, stageSelection(cfg, s))) stageModels[s] = v;
    }
    setBusy(true);
    api.createTask({ projectId: project, title: title.trim(), description: description.trim(), stageModels, queue }).then(onClose, (e: unknown) => { setBusy(false); reportError(e); });
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    create(true);
  };

  return (
    <>
      <Dialog wide onClose={onClose} labelledBy="bd-new" onSubmit={submit}>
        <h2 id="bd-new" className="h-dlg">{t("board.new.title")}</h2>
        <label className="field"><span className="lbl">{t("board.new.name")}</span><input className="input" value={title} onChange={(e) => setTitle(e.target.value)} /></label>
        <label className="field"><span className="lbl">{t("board.new.description")}</span><textarea className="input" rows={4} value={description} onChange={(e) => setDescription(e.target.value)} /></label>
        <div className="field">
          <label className="lbl" htmlFor="bd-new-project">{t("board.new.project")}</label>
          <Dropdown
            id="bd-new-project"
            className="input"
            value={project}
            options={projects.map((p) => ({ value: p.id, label: p.name }))}
            actions={[{ label: t("board.new.addProject"), icon: "plus", onSelect: add.start }]}
            onChange={(id) => { setProject(id); setChosen({}); }}
          />
        </div>
        <fieldset className="fieldset">
          <legend>{t("board.new.models")}</legend>
          <div className="bd-fields">
            {AGENT_STAGES.map((s) => (
              <div key={s} className="col" style={{ gap: 6 }}>
                <span className="sub">{t(`stage.${s}`)}</span>
                <button type="button" className="sel-btn ghost" aria-haspopup="dialog" aria-label={t("picker.modelOf", { name: t(`stage.${s}`) })} onClick={(e) => setPicking({ stage: s, anchor: e.currentTarget })}>
                  <span className="lbl" title={selectionAccount(t, accounts, valueFor(s)).title || undefined}><AccountMark color={selectionAccount(t, accounts, valueFor(s)).color} />{selectionSummary(t, accounts, valueFor(s))}</span>
                  <span className="chev"><Icon name="chevronDown" size={16} /></span>
                </button>
              </div>
            ))}
          </div>
        </fieldset>
        <div className="dlg-actions" style={{ flexWrap: "wrap", paddingTop: 6 }}>
          <Button style={{ marginRight: "auto" }} onClick={onClose}>{t("common.cancel")}</Button>
          <Button disabled={!valid} onClick={() => create(false)}>{t("board.new.backlog")}</Button>
          <Button type="submit" variant="solid" disabled={!valid}>{t("board.new.queue")}</Button>
        </div>
      </Dialog>
      {add.dialog}
      {picking && (
        <ModelPicker
          title={t("picker.modelOf", { name: t(`stage.${picking.stage}`) })}
          note={t("picker.appliesThisTask")}
          value={valueFor(picking.stage)}
          accounts={accounts}
          anchor={picking.anchor}
          onChange={(v) => setChosen((c) => ({ ...c, [picking.stage]: v }))}
          onClose={() => setPicking(null)}
          onConnect={() => { onClose(); nav.openSettings("providers"); }}
        />
      )}
    </>
  );
}
