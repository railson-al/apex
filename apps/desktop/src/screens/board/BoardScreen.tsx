import { type DragEvent, useEffect, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { Dropdown } from "../../components/Dropdown";
import { Icon } from "../../components/Icon";
import { AccountMark, AccountTag } from "../../components/AccountMark";
import { ModelPicker, selectionAccount, selectionSummary } from "../../components/ModelPicker";
import { StatusIcon } from "../../components/StatusIcon";
import { WindowControls } from "../../components/WindowControls";
import { useLocale, useT } from "../../i18n";
import { noteText } from "../../i18n/describe";
import { nav, useNav } from "../../nav";
import { useAccounts, useBoard, useProjectBoards, useProjects, useThread, useThreads } from "../../store";
import { reportError } from "../../toast";
import type { AgentStage, BoardConfig, Selection, Stage, Thread } from "../../types";
import { NewTaskDialog } from "./NewTaskDialog";
import { TaskPanel } from "./TaskPanel";
import { STAGES, boardTasks, byStage, canReorder, discardsOutput, dropPosition, isAgentStage, stageSelection, summary } from "./boardLogic";
import "./board.css";

type Move = { thread: Thread; target: Stage; position?: number };
type Hover = { stage: Stage; before: string | null };

/** Moves a task, asking first when going back would throw output away (spec rule 7). */
export function useMoveTask() {
  const [pending, setPending] = useState<Move | null>(null);
  const run = (m: Move) => void api.moveTask(m.thread.id, m.target, m.position).catch(reportError);
  const request = (m: Move) => {
    if (m.target === "done" || (m.target === m.thread.stage && m.position === undefined)) return;
    if (discardsOutput(m.thread, m.target)) setPending(m);
    else run(m);
  };
  return { pending, request, cancel: () => setPending(null), confirm: () => { if (pending) run(pending); setPending(null); } };
}

export function BoardScreen() {
  const t = useT();
  const locale = useLocale();
  const accounts = useAccounts();
  const projects = useProjects();
  const threads = useThreads();
  const board = useBoard();
  const projectBoards = useProjectBoards();
  const { taskId, newTask } = useNav();
  const open = useThread(taskId);
  const [filter, setFilter] = useState<string | null>(null);
  const [picking, setPicking] = useState<{ stage: AgentStage; anchor: HTMLElement } | null>(null);
  const [drag, setDrag] = useState<string | null>(null);
  const [hover, setHover] = useState<Hover | null>(null);
  const move = useMoveTask();

  const all = boardTasks(threads, null);
  const shown = filter ? all.filter((x) => x.projectId === filter) : all;
  const cols = byStage(shown);
  const { working, waiting } = summary(all);
  const cfg: BoardConfig | null = (filter ? projectBoards[filter] : undefined) ?? board;
  const ready = accounts.length > 0 && cfg !== null;

  // The engine checks GitHub when the board opens and when the window gains focus (plan, decision 3).
  const doneIds = all.filter((x) => x.stage === "done" && x.pr).map((x) => x.id).join(",");
  useEffect(() => {
    const run = () => { for (const id of doneIds.split(",").filter(Boolean)) void api.prRefresh(id).catch(() => undefined); };
    run();
    window.addEventListener("focus", run);
    return () => window.removeEventListener("focus", run);
  }, [doneIds]);

  const saveStage = (stage: AgentStage, selection: Selection) => {
    if (!cfg) return;
    const current = cfg.stages[stage];
    const next: BoardConfig = { ...cfg, stages: { ...cfg.stages, [stage]: { reserve: current?.reserve ?? null, selection } } };
    void api.updateBoard(filter, next).catch(reportError);
  };

  // ---- drag and drop
  const slot = (e: DragEvent<HTMLElement>, stage: Stage): Hover => {
    const card = (e.target as HTMLElement).closest<HTMLElement>("[data-task]");
    if (!card || !canReorder(stage)) return { stage, before: null };
    const rect = card.getBoundingClientRect();
    const lower = e.clientY > rect.top + rect.height / 2;
    const before = lower ? ((card.nextElementSibling as HTMLElement | null)?.dataset.task ?? null) : (card.dataset.task ?? null);
    return { stage, before };
  };
  const over = (e: DragEvent<HTMLElement>, stage: Stage) => {
    if (!drag || stage === "done") return;
    e.preventDefault();
    const h = slot(e, stage);
    if (!hover || hover.stage !== h.stage || hover.before !== h.before) setHover(h);
  };
  const drop = (e: DragEvent<HTMLElement>, stage: Stage) => {
    const dragged = threads.find((x) => x.id === drag);
    setDrag(null);
    setHover(null);
    if (!dragged || stage === "done") return;
    e.preventDefault();
    const { before } = slot(e, stage);
    if (before === dragged.id) return;
    const position = canReorder(stage) ? dropPosition(cols[stage].filter((x) => x.id !== dragged.id), before) : undefined;
    move.request({ thread: dragged, target: stage, position });
  };

  const note = (th: Thread) => noteText(t, locale, th.note, th, accounts);
  const hint = (stage: Stage) => (stage === "backlog" || stage === "todo" || stage === "done" ? t(`board.hint.${stage}`) : null);

  return (
    <>
      <aside className="rail">
        <WindowControls side="left" />
        <div className="rail-mark" role="img" aria-label={t("common.appName")}>A</div>
        <nav className="rail-nav" aria-label={t("board.nav")}>
          <button type="button" className="nav rail-link" aria-label={t("common.threads")} title={t("common.threads")} onClick={() => nav.openThreads()}><Icon name="chat" size={20} /></button>
          <button type="button" className="nav rail-link" aria-label={t("common.board")} title={t("common.board")} aria-current="page"><Icon name="board" size={20} /></button>
          <span style={{ flex: 1 }} />
          <button type="button" className="nav rail-link" aria-label={t("common.settings")} title={t("common.settings")} onClick={() => nav.openSettings()}><Icon name="settings" size={20} /></button>
        </nav>
      </aside>
      <main className="main bd-main">
        <div className="winbar"><WindowControls side="right" /></div>
        <header className="bd-head">
          <div className="col">
            <h1 className="h-page">{t("common.board")}</h1>
            <p>{t("board.summary", { working: t("board.summary.working", { count: working }), waiting: t("board.summary.waiting", { count: waiting }) })}</p>
          </div>
          <div className="bd-tools">
            <Dropdown
              className="btn ghost"
              aria-label={t("board.filter.label")}
              value={filter ?? ""}
              options={[{ value: "", label: t("board.filter.all") }, ...projects.map((p) => ({ value: p.id, label: p.name }))]}
              onChange={(id) => setFilter(id || null)}
            />
            <Button variant="solid" disabled={!ready} onClick={() => nav.setNewTask(true)}><Icon name="plus" />{t("board.new")}</Button>
          </div>
        </header>
        {!ready ? (
          <div className="bd-empty">
            <h2>{t("board.empty.title")}</h2>
            <p>{t("board.empty.text")}</p>
            <Button variant="solid" onClick={() => nav.openSettings("providers")}>{t("board.empty.action")}</Button>
          </div>
        ) : (
          <div className="bd-cols">
            {STAGES.map((stage) => {
              const sel = isAgentStage(stage) ? stageSelection(cfg, stage) : null;
              const who = selectionAccount(t, accounts, sel);
              const name = t(`stage.${stage}`);
              return (
                <section key={stage} className={`bd-col${hover?.stage === stage ? " over" : ""}`} aria-label={name} onDragOver={(e) => over(e, stage)} onDrop={(e) => drop(e, stage)}>
                  <h2><span>{name}</span><span>{cols[stage].length}</span></h2>
                  {isAgentStage(stage) ? (
                    <button type="button" className="bd-chip ghost" aria-haspopup="dialog" aria-label={t("picker.modelOf", { name })} title={who.title || undefined} onClick={(e) => setPicking({ stage, anchor: e.currentTarget })}>
                      <span className="ell"><AccountMark color={who.color} />{selectionSummary(t, accounts, sel)}</span>
                      <span className="chev"><Icon name="chevronDown" size={16} /></span>
                    </button>
                  ) : (
                    <div className="bd-hint">{hint(stage)}</div>
                  )}
                  <div className="bd-list rol">
                    {cols[stage].map((th) => {
                      const tone = th.status === "needs_you" ? "warn" : th.status === "failed" ? "bad" : "";
                      const text = note(th);
                      const mark = hover?.stage === stage && drag !== th.id ? (hover.before === th.id ? " before" : "") : "";
                      const last = hover?.stage === stage && hover.before === null && cols[stage].at(-1)?.id === th.id ? " after" : "";
                      return (
                        <button
                          key={th.id} type="button" className={`card bd-card${drag === th.id ? " dragging" : ""}${mark}${last}`} data-task={th.id} draggable
                          onDragStart={(e) => { setDrag(th.id); e.dataTransfer?.setData("text/plain", th.id); if (e.dataTransfer) e.dataTransfer.effectAllowed = "move"; }}
                          onDragEnd={() => { setDrag(null); setHover(null); }}
                          onClick={() => nav.setTask(th.id)}
                        >
                          <span className="tt"><span className="proj">{projects.find((p) => p.id === th.projectId)?.name}<AccountTag account={accounts.find((a) => a.id === th.selection.accountId)} /></span><span className="name">{th.title}</span></span>
                          {text && (
                            <span className={`bd-note ${tone}`}>
                              <span className="ico"><StatusIcon status={th.status} size={15} /></span>
                              <span>{text}</span>
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </section>
              );
            })}
          </div>
        )}
      </main>
      {open && taskId && <TaskPanel key={open.id} thread={open} onClose={() => nav.setTask(null)} onMove={(target) => move.request({ thread: open, target })} />}
      {newTask && ready && <NewTaskDialog projectId={filter} onClose={() => nav.setNewTask(false)} />}
      {picking && (
        <ModelPicker
          title={t("picker.modelOf", { name: t(`stage.${picking.stage}`) })}
          note={t("picker.appliesNextTasks")}
          value={stageSelection(cfg, picking.stage)}
          accounts={accounts}
          anchor={picking.anchor}
          onChange={(s) => s && saveStage(picking.stage, s)}
          onClose={() => setPicking(null)}
          onConnect={() => nav.openSettings("providers")}
        />
      )}
      {move.pending && (
        <Dialog onClose={move.cancel} labelledBy="bd-move">
          <h2 id="bd-move" className="h-dlg">{t("board.move.title", { stage: t(`stage.${move.pending.target}`) })}</h2>
          <p style={{ margin: 0 }}>{t("board.move.text")}</p>
          <div className="dlg-actions">
            <Button onClick={move.cancel}>{t("common.cancel")}</Button>
            <Button variant="solid" className="danger" onClick={move.confirm}>{t("board.move.confirm")}</Button>
          </div>
        </Dialog>
      )}
    </>
  );
}
