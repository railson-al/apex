import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api";
import { DRAG, WindowControls } from "../../components/WindowControls";
import { demoParams } from "../../demoParams";
import { useT } from "../../i18n";
import { nav, useNav } from "../../nav";
import { useAccounts, useProjects, useSettings, useThread, useThreads } from "../../store";
import { canResume, isWorking } from "../../threadState";
import { reportError } from "../../toast";
import type { Thread } from "../../types";
import { Composer } from "./Composer";
import { Conversation } from "./Conversation";
import { NewThread, EmptyHeading } from "./NewThread";
import { Panel, type PanelTab } from "./Panel";
import { Sidebar } from "./Sidebar";
import { groupThreads } from "./grouping";
import "./threads.css";

/** An existing thread: its conversation, composer and (in the screen) the side panel. */
function ThreadPane({ thread }: { thread: Thread }) {
  const t = useT();
  const accounts = useAccounts();
  const projects = useProjects();
  const project = projects.find((p) => p.id === thread.projectId);
  const input = useRef<HTMLTextAreaElement | null>(null);
  const [changing, setChanging] = useState(false);
  const waiting = thread.status === "needs_you" && thread.note.type === "plan_ready";
  const changePlan = useCallback(() => {
    setChanging(true);
    input.current?.focus();
  }, []);
  const provider = accounts.find((a) => a.id === thread.selection.accountId)?.provider ?? "claude";
  const placeholder = changing && waiting
    ? t("threads.composer.planChange")
    : thread.status === "queued" ? t("threads.composer.context") : t("threads.composer.placeholder", { provider: t(`provider.${provider}`) });
  return (
    <>
      <Conversation thread={thread} onChangePlan={changePlan} empty={<EmptyHeading project={project?.name ?? ""} />} />
      <Composer
        key={thread.id}
        draftKey={thread.id}
        inputRef={input}
        placeholder={placeholder}
        accounts={accounts}
        selection={thread.selection}
        onSelection={(s) => s && void api.setThreadSelection(thread.id, s).catch(reportError)}
        permission={thread.permission}
        onPermission={(p) => void api.setThreadPermission(thread.id, p).catch(reportError)}
        running={isWorking(thread)}
        resumable={canResume(thread)}
        onStop={() => void api.stopThread(thread.id).catch(reportError)}
        onResume={() => void api.resumeThread(thread.id).catch(reportError)}
        base={thread.worktree ?? project?.path ?? null}
        pickerOpen={!!demoParams.picker}
        pickerNote={thread.stage ? t("picker.appliesNextRun") : undefined}
        onSend={async (text) => {
          const asChange = changing && waiting;
          setChanging(false);
          try {
            await (asChange ? api.requestPlanChange(thread.id, text) : api.sendMessage(thread.id, text));
          } catch (e) {
            // The composer puts the text back: it is still what the user meant, a change to the plan.
            if (asChange) setChanging(true);
            throw e;
          }
        }}
      />
    </>
  );
}

export function ThreadsScreen() {
  const t = useT();
  const threads = useThreads();
  const projects = useProjects();
  const settings = useSettings();
  const { threadId } = useNav();
  const [viewOpen, setViewOpen] = useState(demoParams.view);
  const [tab, setTab] = useState<PanelTab>(demoParams.panel);
  // A new thread being written. It only counts while the thread that was open then is still the one selected.
  const [draft, setDraft] = useState<{ projectId: string | null; from: string | null } | null>(null);

  const groups = useMemo(() => groupThreads(threads, projects, settings.groupBy), [threads, projects, settings.groupBy]);
  const visible = useMemo(() => groups.flatMap((g) => g.items), [groups]);
  const selectedId = (threadId && visible.find((x) => x.id === threadId)?.id) ?? visible[0]?.id ?? null;
  const drafting = draft !== null && draft.from === selectedId;
  const current = useThread(drafting ? null : selectedId);
  const project = projects.find((p) => p.id === (drafting ? (draft?.projectId ?? current?.projectId) : current?.projectId)) ?? projects[0];

  const openId = current?.id ?? null;
  useEffect(() => {
    void api.openThread(openId).catch(reportError);
  }, [openId]);
  useEffect(() => () => void api.openThread(null).catch(() => {}), []);

  const startNew = (projectId: string | null) =>
    setDraft({ projectId: projectId ?? threads.find((x) => x.id === selectedId)?.projectId ?? null, from: selectedId });
  const context = [project?.name, current?.stage ? t("threads.stage", { stage: t(`stage.${current.stage}`) }) : ""].filter(Boolean).join(", ");

  return (
    <>
      <Sidebar
        groups={groups}
        currentId={drafting ? null : selectedId}
        viewOpen={viewOpen}
        onView={setViewOpen}
        onOpen={(id) => {
          setDraft(null);
          nav.openThread(id);
        }}
        onNew={startNew}
      />
      <main className="main">
        <header className="top" {...DRAG}>
          <h1 {...DRAG}>{current ? current.title : t("threads.new")}</h1>
          <span className="ctx" {...DRAG}>{context}</span>
          <WindowControls side="right" />
        </header>
        <div className="split">
          <section className="chat-wrap" aria-label={t("threads.conversation")}>
            {current ? (
              <ThreadPane key={current.id} thread={current} />
            ) : (
              <NewThread
                projectId={project?.id ?? null}
                onProject={(id) => setDraft({ projectId: id, from: selectedId })}
                onCreated={(id) => {
                  setDraft(null);
                  nav.openThread(id);
                }}
              />
            )}
          </section>
          {current && <Panel key={current.id} threadId={current.id} tab={tab} onTab={setTab} />}
        </div>
      </main>
    </>
  );
}
