import { memo, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api } from "../../api";
import { AccountMark } from "../../components/AccountMark";
import { useAppRoot } from "../../components/AppRoot";
import { useFocusTrap } from "../../components/Dialog";
import { Icon, type IconName } from "../../components/Icon";
import { rootScale } from "../../components/placement";
import { ColumnButton, type SideColumnState, shortcutLabel } from "../../components/SideColumn";
import { selectionSummary } from "../../components/ModelPicker";
import { StatusIcon } from "../../components/StatusIcon";
import { DRAG, WindowControls } from "../../components/WindowControls";
import { type T, useLocale, useT } from "../../i18n";
import { accountLabel, noteText } from "../../i18n/describe";
import { nav } from "../../nav";
import { getStore, useAccounts, useSettings } from "../../store";
import { reportError } from "../../toast";
import type { Account, AccountColor, CardField, GroupBy, Thread } from "../../types";
import type { Group } from "./grouping";

const FIELDS = ["model", "account", "branch", "worktree"] as const satisfies readonly CardField[];
const GROUPS = ["project", "status"] as const satisfies readonly GroupBy[];

const save = (change: (s: ReturnType<typeof getStore>["settings"]) => ReturnType<typeof getStore>["settings"]) =>
  void api.updateSettings(change(getStore().settings)).catch(reportError);

const baseName = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;

type Detail = { icon: IconName; text: string; mono: boolean; mark?: AccountColor | null; title?: string };

function details(t: T, accounts: readonly Account[], th: Thread, fields: readonly CardField[]): Detail[] {
  const account = accounts.find((a) => a.id === th.selection.accountId);
  const rows = fields.map((f): Detail | false | undefined => {
    switch (f) {
      case "model": return { icon: "cpu", text: selectionSummary(t, accounts, th.selection), mono: false };
      case "account": return account && { icon: "account", text: accountLabel(t, accounts, account), mono: false, mark: account.color, title: account.email ?? undefined };
      case "branch": return th.branch !== null && { icon: "branch", text: th.branch, mono: true };
      case "worktree": return th.worktree !== null && { icon: "folder", text: baseName(th.worktree), mono: true };
      default: return undefined;
    }
  });
  return rows.flatMap((r) => (r ? [r] : []));
}

type CardProps = { thread: Thread; current: boolean; byStatus: boolean; project: string; fields: readonly CardField[]; accounts: readonly Account[]; onOpen: (id: string) => void };

const ThreadCard = memo(function ThreadCard({ thread, current, byStatus, project, fields, accounts, onOpen }: CardProps) {
  const t = useT();
  const locale = useLocale();
  const rows = details(t, accounts, thread, fields);
  const tone = !byStatus && thread.status === "needs_you" ? "warn" : !byStatus && thread.status === "failed" ? "bad" : "";
  return (
    <button type="button" className="card tl-card" aria-current={current || undefined} onClick={() => onOpen(thread.id)}>
      <span className="ico"><StatusIcon status={thread.status} /></span>
      <span className="txt">
        <span className="title ell">{thread.title}</span>
        <span className={`note ell ${tone}`}>{byStatus ? project : noteText(t, locale, thread.note, thread, accounts)}</span>
        {rows.length > 0 && (
          <span className="tl-det">
            {rows.map((r) => (
              <span key={r.icon} className="tl-det-row" title={r.title}>
                <Icon name={r.icon} size={14} />
                <span className={`ell${r.mono ? " mono" : ""}`}>{r.mark && <AccountMark color={r.mark} />}{r.text}</span>
              </span>
            ))}
          </span>
        )}
      </span>
    </button>
  );
});

/** `edge`: the sidebar. The popover opens beside it, wherever its width has been set. */
function ViewOptions({ edge, onClose }: { edge: HTMLElement | null; onClose: () => void }) {
  const t = useT();
  const root = useAppRoot();
  const [left, setLeft] = useState<number | undefined>(undefined);
  useLayoutEffect(() => {
    if (edge) setLeft((edge.getBoundingClientRect().right - root.getBoundingClientRect().left) / rootScale(root) + 8);
  }, [edge, root]);
  const settings = useSettings();
  const node = useRef<HTMLElement | null>(null);
  const onKeyDown = useFocusTrap(node, onClose);
  return createPortal(
    <div className="pk-layer">
      <button type="button" tabIndex={-1} className="pk-close" aria-label={t("threads.view.close")} onClick={onClose} />
      <section ref={node} className="pop vo" style={{ left }} role="dialog" aria-label={t("threads.view.title")} tabIndex={-1} onKeyDown={onKeyDown}>
        <fieldset>
          <legend>{t("threads.view.groupBy")}</legend>
          {GROUPS.map((g) => (
            <label key={g} className="row check-row">
              <input type="radio" className="radio" name="group" checked={settings.groupBy === g} onChange={() => save((s) => ({ ...s, groupBy: g }))} />
              <span>{t(`threads.view.${g}`)}</span>
            </label>
          ))}
        </fieldset>
        <fieldset>
          <legend>{t("threads.view.fields")}</legend>
          {FIELDS.map((f) => (
            <label key={f} className="row check-row">
              <input
                type="checkbox"
                className="radio"
                checked={settings.cardFields.includes(f)}
                onChange={() => save((s) => ({ ...s, cardFields: FIELDS.filter((x) => (x === f ? !s.cardFields.includes(x) : s.cardFields.includes(x))) }))}
              />
              <span>{t(`threads.view.${f}`)}</span>
            </label>
          ))}
        </fieldset>
      </section>
    </div>,
    root,
  );
}

type Props = {
  /** Gives the sidebar its "hide" button. */
  column?: SideColumnState;
  groups: readonly Group[];
  currentId: string | null;
  viewOpen: boolean;
  onView: (open: boolean) => void;
  onOpen: (id: string) => void;
  onNew: (projectId: string | null) => void;
};

export function Sidebar({ column, groups, currentId, viewOpen, onView, onOpen, onNew }: Props) {
  const t = useT();
  const accounts = useAccounts();
  const { groupBy, cardFields } = useSettings();
  const byStatus = groupBy === "status";
  const projectName = (id: string) => getStore().projects.find((p) => p.id === id)?.name ?? "";
  const [aside, setAside] = useState<HTMLElement | null>(null);
  return (
    <aside ref={setAside} className="side">
      <WindowControls side="left" />
      <div className="brand-row" {...DRAG}>
        <span className="brand">{t("common.appName")}</span>
        <span className="tools">
          <button type="button" className="ghost ibtn" aria-label={t("threads.view.title")} title={t("threads.view.title")} aria-expanded={viewOpen} aria-haspopup="dialog" onClick={() => onView(!viewOpen)}>
            <Icon name="filter" />
          </button>
          <button type="button" className="ghost ibtn" aria-label={t("threads.new")} title={t("threads.new")} onClick={() => onNew(null)}><Icon name="plus" /></button>
          {column && <ColumnButton column={column} action="hide" shortcut={shortcutLabel()} />}
        </span>
      </div>
      <nav className="nav-list" aria-label={t("threads.nav")}>
        <button type="button" className="nav" aria-current="page"><Icon name="chat" />{t("common.threads")}</button>
        <button type="button" className="nav" onClick={() => nav.openBoard()}><Icon name="board" />{t("common.board")}</button>
      </nav>
      <div className="tl-scroll rol">
        {groups.map((g) => (
          <section key={g.key} className="tl-group" aria-label={g.project?.name ?? t(`status.${g.status ?? "done"}`)}>
            <h2><span>{g.project?.name ?? t(`status.${g.status ?? "done"}`)}</span><span>{g.items.length}</span></h2>
            {g.items.length === 0 && g.project && (
              <button type="button" className="ghost tl-empty" onClick={() => onNew(g.project?.id ?? null)}><Icon name="plus" size={16} />{t("threads.new")}</button>
            )}
            {g.items.map((th) => (
              <ThreadCard key={th.id} thread={th} current={th.id === currentId} byStatus={byStatus} project={projectName(th.projectId)} fields={cardFields} accounts={accounts} onOpen={onOpen} />
            ))}
          </section>
        ))}
      </div>
      <button type="button" className="nav" onClick={() => nav.openSettings()}><Icon name="settings" />{t("common.settings")}</button>
      {viewOpen && <ViewOptions edge={aside} onClose={() => onView(false)} />}
    </aside>
  );
}
