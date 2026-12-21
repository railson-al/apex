import { type ReactNode, useRef, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dropdown } from "../../components/Dropdown";
import { selectAccount } from "../../components/ModelPicker";
import { TrustDialog } from "../../components/TrustDialog";
import { useAddProject } from "../../components/addProject";
import { useT } from "../../i18n";
import { providerName } from "../../i18n/describe";
import { nav } from "../../nav";
import { getStore, useAccounts, usePrograms, useProjects, useSettings } from "../../store";
import { reportError } from "../../toast";
import type { Permission, Project, Selection, ThreadId } from "../../types";
import { Composer, clearDraft, setDraft } from "./Composer";
import { NO_CHOICE, WorkspaceBar, type WorkspaceChoice, effectiveMode, useBranches, workspaceOf } from "./WorkspaceBar";

const SLOT = "\u0000";

/** "What shall we do in {project}?", with the project as given (plain text or a select). */
export function EmptyHeading({ project }: { project: ReactNode }) {
  const t = useT();
  const [before = "", after = ""] = t("threads.emptyHeading", { project: SLOT }).split(SLOT);
  return <h2 className="empty-h">{before}{project}{after}</h2>;
}

type Props = { projectId: string | null; onProject: (id: string) => void; onCreated: (id: ThreadId) => void };

/** A thread that does not exist yet: the engine creates it with the first message. */
export function NewThread({ projectId, onProject, onCreated }: Props) {
  const t = useT();
  const projects = useProjects();
  const accounts = useAccounts();
  const programs = usePrograms();
  const project: Project | undefined = projects.find((p) => p.id === projectId) ?? projects[0];
  const [picked, setPicked] = useState<Selection | null>(null);
  const settings = useSettings();
  // Starts as the setting says; what the user picks here is only for this thread.
  const [pickedPermission, setPermission] = useState<Permission | null>(null);
  const permission = pickedPermission ?? settings.defaultPermission;
  // Where it works: starts from the settings each time, and what is picked here is for this thread only. A pick belongs to
  // the project it was made in (its branches are not another project's).
  const [placed, setPlaced] = useState<{ projectId: string; choice: WorkspaceChoice } | null>(null);
  const choice = placed && placed.projectId === project?.id ? placed.choice : NO_CHOICE;
  const branches = useBranches(project?.id ?? null);
  const mode = effectiveMode(settings, branches?.branches ?? null, choice);
  const [creating, setCreating] = useState(false);
  const [trusting, setTrusting] = useState<{ project: Project; text: string } | null>(null);
  const [nonce, setNonce] = useState(0);
  const input = useRef<HTMLTextAreaElement | null>(null);
  const add = useAddProject((p) => onProject(p.id));

  const usable = accounts.filter((a) => !project?.allowedAccounts || project.allowedAccounts.includes(a.id));
  const first = usable.find((a) => a.state.type === "ready") ?? usable[0];
  const selection = picked && usable.some((a) => a.id === picked.accountId) ? picked : first ? (selectAccount(usable, null, first.id) ?? null) : null;
  const missing = programs.filter((p) => p.path === null).map((p) => p.name);
  // Why no model can be chosen, when none can. An allowed list that names only accounts that are gone stays empty: it never means "every account".
  const blocked: "noneAllowed" | "noModels" | null = selection ? null : usable.length === 0 ? "noneAllowed" : "noModels";

  const create = async (target: Project, text: string) => {
    // Rejecting keeps the text: the composer (or the trust dialog) puts it back and shows the error.
    if (!selection) throw new Error(t(blocked === "noneAllowed" ? "threads.firstRun.noneAllowed" : "threads.firstRun.noModels"));
    // A worktree starts from a branch that is fetched first: it can take seconds, and nothing else may be sent meanwhile.
    setCreating(true);
    try {
      const workspace = workspaceOf(settings, branches?.branches ?? null, choice);
      const thread = await api.createThread({ projectId: target.id, selection, permission, text, workspace });
      getStore().apply({ type: "thread", thread }); // the event may still be on its way
      onCreated(thread.id);
    } finally {
      setCreating(false);
    }
  };
  const send = async (text: string) => {
    if (!project) return;
    if (!selection) await create(project, text); // refused before asking to trust a project the message cannot be sent in
    else if (!project.trusted) setTrusting({ project, text });
    else await create(project, text);
  };
  const empty = (inner: ReactNode) => (
    <div className="rol conv-scroll"><div className="conv">{inner}</div></div>
  );

  if (!project) {
    return (
      <>
        {empty(
          <div className="first-run">
            <h2 className="empty-h">{t("threads.firstRun.noProject")}</h2>
            <p className="pretty mute">{t("threads.firstRun.noProjectHint")}</p>
            <div><Button variant="solid" onClick={add.start}>{t("threads.addProject")}</Button></div>
          </div>,
        )}
        {add.dialog}
      </>
    );
  }
  if (accounts.length === 0) {
    return empty(
      <div className="first-run">
        <h2 className="empty-h">{t("threads.firstRun.noAccount")}</h2>
        <p className="pretty mute">{t("threads.firstRun.noAccountHint")}</p>
        <div><Button variant="solid" onClick={() => nav.openSettings("providers")}>{t("threads.firstRun.connect")}</Button></div>
      </div>,
    );
  }
  const provider = providerName(t, accounts.find((a) => a.id === selection?.accountId)?.provider ?? "claude");
  return (
    <>
      {empty(
        <>
          <EmptyHeading
            project={
              <Dropdown
                className="proj-pick"
                chevron={20}
                aria-label={t("threads.project")}
                value={project.id}
                options={projects.map((p) => ({ value: p.id, label: p.name }))}
                actions={[{ label: `${t("threads.addProject")}…`, icon: "plus", onSelect: add.start }]}
                onChange={onProject}
              />
            }
          />
          {blocked && (
            <p className="first-line" role="status">
              {t(blocked === "noneAllowed" ? "threads.firstRun.noneAllowed" : "threads.firstRun.noModels")}{" "}
              <button type="button" className="link" onClick={() => nav.openSettings(blocked === "noneAllowed" ? "stages" : "providers")}>
                {t(blocked === "noneAllowed" ? "threads.firstRun.openProjectSettings" : "threads.firstRun.openConnections")}
              </button>
            </p>
          )}
          {missing.length > 0 && (
            <p className="first-line" role="status">
              {t("threads.firstRun.programs", { names: missing.join(", ") })}{" "}
              <button type="button" className="link" onClick={() => nav.openSettings("providers")}>{t("threads.firstRun.openSettings")}</button>
            </p>
          )}
        </>,
      )}
      <Composer
        key={`new-${nonce}`}
        draftKey="new"
        autoFocus
        inputRef={input}
        placeholder={t("threads.composer.placeholder", { provider })}
        accounts={usable}
        selection={selection}
        onSelection={(s) => setPicked(s)}
        permission={permission}
        onPermission={setPermission}
        running={false}
        resumable={false}
        onStop={() => {}}
        onResume={() => {}}
        base={project.path}
        onSend={send}
        sendingNote={
          choice.branch && mode === "current" && choice.branch !== branches?.branches?.current
            ? t("workspace.switching", { branch: choice.branch })
            : mode === "worktree" ? t("workspace.preparing") : undefined
        }
        footer={
          <WorkspaceBar
            project={project}
            settings={settings}
            state={branches}
            choice={choice}
            onChoice={(c) => setPlaced({ projectId: project.id, choice: c })}
            disabled={creating}
          />
        }
      />
      {add.dialog}
      {trusting && (
        <TrustDialog
          project={trusting.project}
          onDone={(trusted) => {
            const { project: target, text } = trusting;
            setTrusting(null);
            if (trusted) {
              clearDraft("new");
              void create({ ...target, trusted: true }, text).catch((e: unknown) => {
                setDraft("new", text);
                setNonce((n) => n + 1);
                reportError(e);
              });
            } else {
              setDraft("new", text);
              setNonce((n) => n + 1);
            }
          }}
        />
      )}
    </>
  );
}
