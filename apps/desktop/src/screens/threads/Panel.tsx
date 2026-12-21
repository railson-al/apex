import { type KeyboardEvent, useRef, useState } from "react";
import { LazyTerminal } from "../../components/LazyTerminal";
import { ColumnButton, type SideColumnState } from "../../components/SideColumn";
import { useT } from "../../i18n";
import type { ThreadId } from "../../types";
import { FilesTab } from "./FilesTab";
import { GitTab } from "./GitTab";
import { PrTab } from "./PrTab";

export const TABS = ["files", "git", "pr", "terminal"] as const;
export type PanelTab = (typeof TABS)[number];

type Props = { column: SideColumnState; threadId: ThreadId; tab: PanelTab; onTab: (tab: PanelTab) => void };

/** The right panel. Give it `key={threadId}`: its open folders and terminal belong to one thread. */
export function Panel({ column, threadId, tab, onTab }: Props) {
  const t = useT();
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const seeded = useRef(false);
  const [selected, setSelected] = useState<string | null>(null);
  // The terminal opens the first time its tab is shown and is then kept, hidden, while other tabs are shown.
  const [terminalUsed, setTerminalUsed] = useState(tab === "terminal");
  const tabs = useRef<Record<string, HTMLButtonElement | null>>({});
  if (tab === "terminal" && !terminalUsed) setTerminalUsed(true);

  const onKeyDown = (e: KeyboardEvent) => {
    const at = TABS.indexOf(tab);
    const next = e.key === "ArrowRight" ? TABS[(at + 1) % TABS.length] : e.key === "ArrowLeft" ? TABS[(at + TABS.length - 1) % TABS.length] : e.key === "Home" ? TABS[0] : e.key === "End" ? TABS.at(-1) : undefined;
    if (!next) return;
    e.preventDefault();
    onTab(next);
    tabs.current[next]?.focus();
  };
  return (
    <section className="panel" aria-label={t("threads.panel")}>
      <div className="tabs-bar">
        <div role="tablist" className="tabs" aria-label={t("threads.panel")} onKeyDown={onKeyDown}>
          {TABS.map((k) => (
            <button
              key={k}
              ref={(el) => { tabs.current[k] = el; }}
              type="button"
              role="tab"
              id={`tab-${k}`}
              aria-selected={tab === k}
              aria-controls={`tabpanel-${k}`}
              tabIndex={tab === k ? 0 : -1}
              className="ghost tab"
              onClick={() => onTab(k)}
            >
              {t(`threads.tab.${k}`)}
            </button>
          ))}
        </div>
        <ColumnButton column={column} action="hide" />
      </div>
      {TABS.map((k) => {
        const live = k === "terminal" ? terminalUsed : tab === k;
        return (
          <div key={k} role="tabpanel" id={`tabpanel-${k}`} aria-labelledby={`tab-${k}`} className="tabpanel" hidden={tab !== k}>
            {live && k === "files" && <FilesTab threadId={threadId} tree={{ open, setOpen, seeded, selected, setSelected }} />}
            {live && k === "git" && <GitTab threadId={threadId} />}
            {live && k === "pr" && <PrTab threadId={threadId} />}
            {live && k === "terminal" && <LazyTerminal threadId={threadId} />}
          </div>
        );
      })}
    </section>
  );
}
