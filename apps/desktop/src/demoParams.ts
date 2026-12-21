import type { CardField, CodeFont, GroupBy, Language, Settings, TextSize, Theme, WorkspaceMode, WorktreeBase } from "./types";

/**
 * Initial state taken from the URL when the page runs in a browser (demo backend), so a
 * screenshot can match each reference image, e.g.
 *   ?screen=board&open=filtro&theme=dark&group=status
 *
 * screen    threads | board | settings
 * thread    thread id to open (pix, filtro, cupom, next, limite, webhook, repasse, boleto, login, notif)
 * open      board: task whose side panel is open (filtro, login, ...)
 * new       board: 1 opens the "new task" dialog
 * tab       settings tab: providers | stages | data | appearance | about
 * panel     threads right panel: files | git | pr | terminal
 * view      1 opens the "view options" popover
 * compose   1 starts a new thread (the screen with the bar under the message box); `thread` says which project's
 * where     current | worktree: where new threads start     base  remote_default | local_default
 * picker    chat | <anything the screen registers>: opens the model picker on load
 * theme     light | dark | system         group   project | status
 * details   all = show model, account, branch and worktree on the cards
 * lang      en | pt-BR | system (default pt-BR)   size  small | normal | large   code  geist_mono | system
 * os        linux | windows | mac: which window controls are drawn
 */
export type DemoParams = {
  screen: "threads" | "board" | "settings";
  thread: string | null;
  open: string | null;
  newTask: boolean;
  tab: "providers" | "stages" | "data" | "appearance" | "about";
  panel: "files" | "git" | "pr" | "terminal";
  view: boolean;
  compose: boolean;
  picker: string | null;
  os: "linux" | "windows" | "mac" | null;
  settings: Partial<Settings>;
};

const pick = <T extends string>(v: string | null, options: readonly T[]): T | undefined =>
  options.find((o) => o === v);

export function readDemoParams(search: string): DemoParams {
  const q = new URLSearchParams(search);
  const settings: Partial<Settings> = {};
  const theme = pick<Theme>(q.get("theme"), ["light", "dark", "system"]);
  const group = pick<GroupBy>(q.get("group"), ["project", "status"]);
  const lang = pick<Language>(q.get("lang"), ["system", "en", "pt-BR"]);
  const size = pick<TextSize>(q.get("size"), ["small", "normal", "large"]);
  const code = pick<CodeFont>(q.get("code"), ["geist_mono", "system"]);
  if (theme) settings.theme = theme;
  if (group) settings.groupBy = group;
  if (lang) settings.language = lang;
  if (size) settings.textSize = size;
  if (code) settings.codeFont = code;
  const where = pick<WorkspaceMode>(q.get("where"), ["current", "worktree"]);
  const base = pick<WorktreeBase>(q.get("base"), ["remote_default", "local_default"]);
  if (where) settings.newThreadWorkspace = where;
  if (base) settings.worktreeBase = base;
  if (q.get("details") === "all") settings.cardFields = ["model", "account", "branch", "worktree"] satisfies CardField[];
  return {
    screen: pick(q.get("screen"), ["threads", "board", "settings"]) ?? "threads",
    thread: q.get("thread"),
    open: q.get("open"),
    newTask: q.get("new") === "1",
    tab: pick(q.get("tab"), ["providers", "stages", "data", "appearance", "about"]) ?? "providers",
    panel: pick(q.get("panel"), ["files", "git", "pr", "terminal"]) ?? "git",
    view: q.get("view") === "1",
    compose: q.get("compose") === "1",
    picker: q.get("picker"),
    os: pick(q.get("os"), ["linux", "windows", "mac"]) ?? null,
    settings,
  };
}

export const demoParams: DemoParams = readDemoParams(typeof location === "undefined" ? "" : location.search);
