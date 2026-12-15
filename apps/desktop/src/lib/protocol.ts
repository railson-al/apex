// Espelho de crates/apex-protocol/src/lib.rs — manter em sincronia.
/** Deve ser igual a `PROTOCOL_VERSION` do daemon. */
export const PROTOCOL_VERSION = 6;
export const M = {
  PING: "app.ping",
  PROJECT_LIST: "project.list",
  PROJECT_ADD: "project.add",
  PROJECT_REMOVE: "project.remove",
  WORKTREE_LIST: "worktree.list",
  WORKTREE_ADD: "worktree.add",
  WORKTREE_REMOVE: "worktree.remove",
  THREAD_LIST: "thread.list",
  THREAD_CREATE: "thread.create",
  THREAD_DELETE: "thread.delete",
  THREAD_MESSAGES: "thread.messages",
  THREAD_SEND: "thread.send",
  THREAD_CANCEL: "thread.cancel",
  AGENT_STATUS: "agent.status",
  AGENT_UPDATES: "agent.updates",
  AGENT_UPDATE_RUN: "agent.update_run",
  AGENT_MODELS: "agent.models",
  AGENT_LIMITS: "agent.limits",
  AGENT_USAGE_HISTORY: "agent.usage_history",
  GIT_STATUS: "git.status",
  GIT_DIFF: "git.diff",
  GIT_LOG: "git.log",
  GIT_PRS: "git.prs",
  GIT_STAGE: "git.stage",
  GIT_UNSTAGE: "git.unstage",
  GIT_DISCARD: "git.discard",
  GIT_COMMIT: "git.commit",
  GIT_FETCH: "git.fetch",
  GIT_PULL: "git.pull",
  GIT_PUSH: "git.push",
  FS_TREE: "fs.tree",
  FS_READ: "fs.read",
  FS_WRITE: "fs.write",
  TERM_OPEN: "term.open",
  TERM_WRITE: "term.write",
  TERM_RESIZE: "term.resize",
  TERM_CLOSE: "term.close",
  SETTINGS_GET: "settings.get",
  SETTINGS_SET: "settings.set",
  EV_THREAD_EVENT: "thread.event",
  EV_THREAD_STATE: "thread.state",
  EV_AGENT_UPDATE: "agent.update",
  EV_TERM_OUTPUT: "term.output",
  EV_TERM_EXIT: "term.exit",
} as const;

export type AgentKind = "claude" | "codex" | "gemini" | "opencode";
export const AGENTS: AgentKind[] = ["claude", "codex", "gemini", "opencode"];

export interface Project {
  id: string; name: string; path: string; created_at: number;
  icon?: string | null; color?: string | null; default_agent?: AgentKind | null;
}
export interface ProjectMeta { icon?: string | null; color?: string | null; default_agent?: AgentKind | null }
export interface Worktree { path: string; branch: string | null; head: string | null; is_main: boolean; locked: boolean }
export type ThreadState = "idle" | "running" | "error";
export interface Thread {
  id: string; project_id: string; worktree_path: string; agent: AgentKind; title: string;
  agent_session_id: string | null; state: ThreadState; created_at: number;
}
export type PermissionMode = "default" | "accept_edits" | "auto" | "bypass_permissions" | "plan";
export type Effort = "low" | "medium" | "high" | "xhigh" | "max";
/** Modelo oferecido pela CLI instalada. `efforts` vazio = desconhecido. */
export interface ModelInfo { id: string; label: string; efforts: Effort[]; description?: string }
/** Resposta de `agent.models`; `models` vazio = usar a lista fixa do app. */
export interface AgentModels { agent: AgentKind; models: ModelInfo[]; error?: string }
/** Opções de um turno (`thread.send`). Ausente = padrão da CLI. */
export interface RunOptions { model?: string; effort?: Effort; permission_mode?: PermissionMode }
export type Role = "user" | "assistant" | "tool" | "system";
export interface Message { id: string; thread_id: string; role: Role; content: string; created_at: number }
export type AgentEvent =
  | { type: "session_started"; session_id: string }
  | { type: "text"; text: string }
  | { type: "tool_use"; name: string; input: string }
  | { type: "tool_result"; output: string }
  | { type: "usage"; input_tokens: number; output_tokens: number; cost_usd: number | null }
  | { type: "error"; message: string }
  | { type: "done" };
export interface UsageTotals { input_tokens: number; output_tokens: number; cost_usd: number; turns: number }
export interface AgentStatus {
  agent: AgentKind; installed: boolean; binary_path: string | null; version: string | null;
  logged_in: boolean | null; usage: UsageTotals;
}
/** Janela de limite da assinatura; `resets_at` em segundos Unix. */
export interface LimitWindow { used_percent: number; window_minutes: number; resets_at: number | null }
export interface AgentLimits {
  agent: AgentKind; plan: string | null; five_hour: LimitWindow | null; weekly: LimitWindow | null;
  updated_at: number | null; error: string | null;
}
export interface UsagePeriod { label: string; hours: number; tokens: number; sessions: number }
export interface AgentUsageHistory { agent: AgentKind; periods: UsagePeriod[]; error: string | null }
export type InstallMethod =
  | "native" | "standalone" | "script" | "npm" | "bun" | "pnpm" | "yarn"
  | "homebrew" | "winget" | "scoop" | "chocolatey" | "nix" | "mise" | "unknown";
export const INSTALL_METHOD_LABEL: Record<InstallMethod, string> = {
  native: "instalador nativo", standalone: "standalone", script: "script oficial", npm: "npm", bun: "bun",
  pnpm: "pnpm", yarn: "yarn", homebrew: "Homebrew", winget: "WinGet", scoop: "Scoop",
  chocolatey: "Chocolatey", nix: "Nix", mise: "mise", unknown: "origem desconhecida",
};
export interface AgentUpdate {
  agent: AgentKind; installed_version: string | null; install_method: InstallMethod | null;
  latest_version: string | null; update_available: boolean;
  update_command: string | null; self_update: boolean; can_run: boolean; error: string | null;
}
export interface AgentUpdateProgress { agent: AgentKind; state: "running" | "done" | "error"; output?: string; update?: AgentUpdate | null }
export interface FileChange { path: string; code: string; orig_path?: string }
export interface RepoStatus { branch: string | null; upstream: string | null; ahead: number; behind: number; changes: FileChange[] }
/** `head` = branch atual (ou HEAD destacado). */
export interface CommitRef { name: string; kind: "head" | "branch" | "remote" | "tag" }
export interface Commit { hash: string; author: string; date: string; subject: string; parents: string[]; refs: CommitRef[] }
export interface PullRequest { number: number; title: string; state: string; author: string; head_ref: string; url: string; is_draft: boolean }
export interface FileNode { name: string; path: string; is_dir: boolean; children?: FileNode[] }
export interface Settings { default_agent: AgentKind; theme: string; worktree_root: string }
export interface DaemonNotification { method: string; params: any }
