import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api";
import { Dropdown, type DropdownOption } from "../../components/Dropdown";
import { Icon } from "../../components/Icon";
import { useT } from "../../i18n";
import type { BaseRef, Branches, Project, Settings, Thread, Workspace, WorkspaceMode } from "../../types";
import "./workspace.css";

/** What the user changed in the bar for this one thread. Null means "what Settings say". */
export type WorkspaceChoice = { mode: WorkspaceMode | null; branch: string | null; base: BaseRef | null };
export const NO_CHOICE: WorkspaceChoice = { mode: null, branch: null, base: null };

export type BranchesState = { projectId: string; branches: Branches | null; failed: boolean };

/**
 * The branches of a project, read when the project changes and when the window gets focus back (the user may have
 * switched branches in a terminal): an event, never a timer. An answer that arrives after the project changed again
 * is dropped.
 */
export function useBranches(projectId: string | null): BranchesState | null {
  const [state, setState] = useState<BranchesState | null>(null);
  const latest = useRef(0);
  const load = useCallback(() => {
    if (!projectId) return;
    const mine = ++latest.current;
    api.listBranches(projectId).then(
      (branches) => mine === latest.current && setState({ projectId, branches, failed: false }),
      () => mine === latest.current && setState({ projectId, branches: null, failed: true }),
    );
  }, [projectId]);
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      window.removeEventListener("focus", load);
      latest.current++; // whatever is still on its way belongs to a project that is no longer shown
    };
  }, [load]);
  return state && state.projectId === projectId ? state : null;
}

/** The base the settings pick: `origin/<default>` when there is an origin and the setting says so, else the local branch. */
export function defaultBase(settings: Settings, branches: Branches): BaseRef | null {
  if (!branches.default) return null;
  return settings.worktreeBase === "remote_default" && branches.hasRemote
    ? { type: "remote", name: branches.default }
    : { type: "local", name: branches.default };
}

const label = (base: BaseRef) => (base.type === "remote" ? `origin/${base.name}` : base.name);
const same = (a: BaseRef | null, b: BaseRef | null) => a?.type === b?.type && a?.name === b?.name;

/** A repository with a commit: the only kind a worktree can start from. */
export const canWorktree = (b: Branches | null) => !!b && b.isRepo && b.hasCommits;

export function effectiveMode(settings: Settings, branches: Branches | null, choice: WorkspaceChoice): WorkspaceMode {
  // While the list loads, or if it fails, the setting stands: the engine refuses what cannot be done.
  if (branches && !canWorktree(branches)) return "current";
  return choice.mode ?? settings.newThreadWorkspace;
}

/** What goes to the engine. A branch that is already checked out is "leave as it is". */
export function workspaceOf(settings: Settings, branches: Branches | null, choice: WorkspaceChoice): Workspace {
  if (effectiveMode(settings, branches, choice) === "worktree") return { type: "worktree", base: choice.base };
  const branch = choice.branch && choice.branch !== branches?.current ? choice.branch : null;
  return { type: "current", branch };
}

type Props = {
  project: Project;
  settings: Settings;
  state: BranchesState | null;
  choice: WorkspaceChoice;
  onChoice: (c: WorkspaceChoice) => void;
  disabled?: boolean;
};

/** Branch names and their hints are long: the menu is wider than the button. */
const MENU = 360;
const BRANCH = <Icon name="branch" size={16} />;
const FOLDER = <Icon name="folder" size={16} />;

/** The slim bar under the message box: where the thread works on the left, the branch (or the base of the worktree) on the right. */
export function WorkspaceBar({ project, settings, state, choice, onChoice, disabled }: Props) {
  const t = useT();
  const branches = state?.branches ?? null;
  const mode = effectiveMode(settings, branches, choice);
  const worktreeOk = !branches || canWorktree(branches);

  const modes: DropdownOption<WorkspaceMode>[] = [
    { value: "current", label: t("workspace.current"), hint: project.path, mark: FOLDER },
    { value: "worktree", label: t("workspace.worktree"), hint: t("workspace.worktreeHint"), mark: FOLDER, disabled: !worktreeOk },
  ];

  let right: React.ReactNode = null;
  if (!state) {
    right = <span className="wb-note">{t("workspace.loading")}</span>;
  } else if (!branches) {
    right = <span className="wb-note" role="status">{t("workspace.failed")}</span>;
  } else if (!branches.isRepo) {
    right = <span className="wb-note" role="status">{t("workspace.notRepo")}</span>;
  } else if (!branches.hasCommits) {
    right = <span className="wb-note" role="status">{t("workspace.noCommits")}</span>;
  } else if (mode === "current") {
    const local = branches.local.map((b): DropdownOption<string> => ({
      value: b.name,
      label: b.name,
      mark: BRANCH,
      disabled: b.inUse !== null,
      hint: b.inUse ? t("workspace.inUse", { path: b.inUse }) : undefined,
    }));
    const known = new Set(branches.local.map((b) => b.name));
    const onlyRemote = branches.remote
      .filter((name) => !known.has(name))
      .map((name, i): DropdownOption<string> => ({ value: name, label: name, mark: BRANCH, hint: t("workspace.remoteOnly"), separator: i === 0 }));
    right = (
      <Dropdown
        className="ghost wb-btn"
        menuWidth={MENU}
        search
        aria-label={t("workspace.branch")}
        title={branches.truncated ? t("workspace.truncated") : undefined}
        value={choice.branch ?? branches.current ?? ""}
        placeholder={branches.detached ? t("workspace.detached") : undefined}
        options={[...local, ...onlyRemote]}
        disabled={disabled}
        onChange={(branch) => onChoice({ ...choice, branch })}
      />
    );
  } else {
    const fallback = defaultBase(settings, branches);
    const fromLabel = (b: BaseRef) => t("workspace.from", { base: label(b) });
    const options: DropdownOption<string>[] = [];
    if (fallback) {
      options.push({ value: "default", label: t("workspace.fromDefault", { base: label(fallback) }), hint: t("workspace.defaultHint"), mark: BRANCH });
    }
    for (const b of branches.local) options.push({ value: `l:${b.name}`, label: fromLabel({ type: "local", name: b.name }), mark: BRANCH });
    for (const [i, name] of branches.remote.entries()) {
      options.push({ value: `r:${name}`, label: fromLabel({ type: "remote", name }), mark: BRANCH, separator: i === 0 });
    }
    const value = !choice.base || same(choice.base, fallback) ? "default" : `${choice.base.type === "remote" ? "r" : "l"}:${choice.base.name}`;
    right = (
      <Dropdown
        className="ghost wb-btn"
        menuWidth={MENU}
        search
        aria-label={t("workspace.base")}
        title={branches.truncated ? t("workspace.truncated") : undefined}
        value={value}
        options={options}
        disabled={disabled}
        onChange={(v) => {
          const base: BaseRef | null = v === "default" ? null : { type: v.startsWith("r:") ? "remote" : "local", name: v.slice(2) };
          onChoice({ ...choice, base });
        }}
      />
    );
  }

  return (
    <section className="wbar" aria-label={t("workspace.bar")}>
      <Dropdown
        className="ghost wb-btn"
        menuWidth={MENU}
        aria-label={t("workspace.mode")}
        value={mode}
        options={modes}
        disabled={disabled}
        onChange={(m) => onChoice({ ...choice, mode: m })}
      />
      <span className="grow" />
      {right}
    </section>
  );
}

/** What a thread that exists says about where it works. The branch itself is in the Git tab, so it is not repeated here. */
export function ThreadWorkspace({ thread, project }: { thread: Thread; project: Project | undefined }) {
  const t = useT();
  if (thread.worktree) {
    return (
      <section className="wbar readonly" aria-label={t("workspace.bar")}>
        <span className="wb-info" title={thread.worktree}>{FOLDER}<span className="ell">{t("workspace.inWorktree")}</span></span>
        <span className="grow" />
        {thread.base && (
          <span className="wb-info" title={label(thread.base)}>{BRANCH}<span className="ell">{t("workspace.from", { base: label(thread.base) })}</span></span>
        )}
      </section>
    );
  }
  if (thread.stage !== null || !project) return null;
  return (
    <section className="wbar readonly" aria-label={t("workspace.bar")}>
      <span className="wb-info" title={project.path}>{FOLDER}<span className="ell">{t("workspace.current")}</span></span>
    </section>
  );
}
