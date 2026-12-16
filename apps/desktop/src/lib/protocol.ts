// Espelho de crates/apex-protocol/src/lib.rs — manter em sincronia.
/** Deve ser igual a `PROTOCOL_VERSION` do daemon. */
export const PROTOCOL_VERSION = 13;

/** Erro de aplicação do daemon: o texto chega como "[código] mensagem". */
export const ERR_WORKTREE_DIRTY = -32010;
export function rpcErrorCode(e: unknown): number | null {
  const m = /^\[(-?\d+)\] /.exec(String(e));
  return m ? Number(m[1]) : null;
}
export function rpcErrorMessage(e: unknown): string {
  return String(e).replace(/^\[-?\d+\] /, "");
}
export const M = {
  PING: "app.ping",
  PROJECT_LIST: "project.list",
  PROJECT_UPDATE_META: "project.update_meta",
  PIPELINE_RESOLVE: "pipeline.resolve",
  EV_PROJECT_UPDATED: "project.updated",
  EV_SETTINGS_UPDATED: "settings.updated",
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
  TASK_PR: "task.pr",
  TASK_PR_REVIEW: "task.pr_review",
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
  TASK_LIST: "task.list",
  TASK_GET: "task.get",
  TASK_CREATE: "task.create",
  TASK_UPDATE: "task.update",
  TASK_MOVE: "task.move",
  TASK_DELETE: "task.delete",
  TASK_ATTACH: "task.attach",
  TASK_DETACH: "task.detach",
  GIT_BRANCHES: "git.branches",
  TASK_APPROVE: "task.approve",
  TASK_REQUEST_CHANGES: "task.request_changes",
  TASK_CANCEL: "task.cancel",
  TASK_RETRY: "task.retry",
  PIPELINE_STATUS: "pipeline.status",
  EV_THREAD_EVENT: "thread.event",
  EV_THREAD_STATE: "thread.state",
  EV_AGENT_UPDATE: "agent.update",
  EV_TERM_OUTPUT: "term.output",
  EV_TERM_EXIT: "term.exit",
  EV_RESYNC: "daemon.resync",
  EV_TASK_UPDATED: "task.updated",
  EV_TASK_DELETED: "task.deleted",
  EV_PIPELINE_STATUS: "pipeline.status",
} as const;

export type AgentKind = "claude" | "codex" | "gemini" | "opencode";
export const AGENTS: AgentKind[] = ["claude", "codex", "gemini", "opencode"];

export interface Project {
  id: string; name: string; path: string; created_at: number;
  icon?: string | null; color?: string | null; default_agent?: AgentKind | null;
  /** Configuração de pipeline do projeto (sobrescreve o global, é sobrescrita pela task). */
  pipeline_config?: Partial<Record<PipelineStage, StageConfig>> | null;
}
export interface ProjectMeta { icon?: string | null; color?: string | null; default_agent?: AgentKind | null }
export interface Worktree { path: string; branch: string | null; head: string | null; is_main: boolean; locked: boolean }
export type ThreadState = "idle" | "running" | "error";
export interface Thread {
  id: string; project_id: string; worktree_path: string; agent: AgentKind; title: string;
  agent_session_id: string | null; state: ThreadState; created_at: number;
  /** Preenchidos só nas threads criadas pela pipeline de uma task (fora da lista `thread.list`). */
  task_id?: string | null;
  stage?: PipelineStage | null;
}
export type PermissionMode = "default" | "accept_edits" | "auto" | "bypass_permissions" | "plan";
export type Effort = "low" | "medium" | "high" | "xhigh" | "max";
/** Modelo oferecido pela CLI instalada. `efforts` vazio = desconhecido. */
export interface ModelInfo { id: string; label: string; efforts: Effort[]; description?: string }
/** Resposta de `agent.models`; `models` vazio = usar a lista fixa do app. */
export interface AgentModels { agent: AgentKind; models: ModelInfo[]; error?: string }
/** Opções de um turno (`thread.send`). Ausente = padrão da CLI. */
export interface RunOptions { model?: string; effort?: Effort; permission_mode?: PermissionMode; /** Modo rápido (Claude e Codex). */ fast?: boolean }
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
export interface PrDetail extends PullRequest {
  head_oid: string;
  reviews: { id: string; author: string; state: string; body: string }[];
  base_ref: string; body: string; mergeable: string; review_decision: string; diff: string;
  checks: { name: string; status: string; conclusion: string; url: string }[];
}
export interface FileNode { name: string; path: string; is_dir: boolean; children?: FileNode[] }
/** Etapas da pipeline com configuração própria (as raias de execução automática). */
export type PipelineStage = "research" | "planning" | "implementing" | "review";
/** Configuração de uma etapa. Campo ausente ou `null` = herda o próximo nível (Task > Projeto > Global > padrão). */
export interface StageConfig {
  agent?: AgentKind | null;
  model?: string | null;
  effort?: Effort | null;
  permission_mode?: PermissionMode | null;
}
export type StageConfigs = Partial<Record<PipelineStage, StageConfig>>;
export type ConfigSource = "task" | "project" | "global" | "project_default" | "app_default" | "cli_default" | "stage_default" | "enforced";
export interface EffectiveStage { stage: PipelineStage; agent: AgentKind; options: RunOptions; sources: Record<"agent" | "model" | "effort" | "permission_mode", ConfigSource> }
export interface TaskUsage { input_tokens: number; output_tokens: number; cost_usd: number | null; reports: number; cost_reports: number; unreported_threads: number }
export interface TaskStageUsage { stage: TaskStage | null; agent: AgentKind; usage: TaskUsage }
export interface PrSummary { checked_at: number; mergeable: string; review_decision: string; checks: PrDetail["checks"] }
export interface PipelineSettings {
  /** Execuções simultâneas (padrão 2, mínimo 1). */
  max_concurrent: number;
  /** Tentativas de correção no review (padrão 3, mínimo 1; usado a partir da Fase 3). */
  max_review_attempts: number;
  stages: Partial<Record<PipelineStage, StageConfig>>;
}
export interface Settings { default_agent: AgentKind; theme: string; worktree_root: string; pipeline: PipelineSettings }
export type TaskStage =
  | "backlog" | "todo" | "research" | "planning" | "awaiting_approval"
  | "implementing" | "review" | "pull_request" | "done" | "canceled";
export type TaskStatus = "idle" | "queued" | "running" | "waiting_human" | "blocked" | "error";
export type TaskPriority = "low" | "medium" | "high" | "urgent";
export interface TaskAttachment { id: string; task_id: string; name: string; mime: string; size: number; path: string; created_at: number }
export interface Task {
  usage?: TaskUsage;
  pr_summary?: PrSummary | null;
  id: string;
  /** Sequencial por projeto; exibido como `#number`. */
  number: number;
  project_id: string;
  title: string;
  /** Markdown. */
  description: string;
  base_branch: string;
  priority: TaskPriority;
  stage: TaskStage;
  /** Fase 1: "idle", ou "queued" quando stage = "todo". */
  status: TaskStatus;
  /** Ordem dentro da raia (menor = primeiro). */
  queue_pos: number;
  branch: string | null;
  worktree_path: string | null;
  agent_config: unknown | null;
  review_attempts: number;
  pr_number: number | null;
  pr_url: string | null;
  pr_state: string | null;
  error: string | null;
  created_at: number;
  updated_at: number;
  attachments: TaskAttachment[];
}
export interface TaskEvent { id: string; task_id: string; kind: string; message: string; created_at: number }
/** Resultado estruturado do review no bloco final de um artefato. */
export interface ReviewResult {
  verdict: "approved" | "changes_requested";
  summary: string;
  findings: string[];
}

/** Saída de etapa (research, plan, implementation, review) ou feedback humano. */
export interface TaskArtifact {
  id: string; task_id: string; stage: TaskStage; kind: string; version: number;
  /** Markdown. */
  content: string; thread_id: string | null; created_at: number;
}
/** Thread criada por uma etapa da task (execução em modo somente leitura no detalhe). */
export interface TaskThreadRef { id: string; stage: TaskStage; state: ThreadState; agent: AgentKind; created_at: number }
/** Resposta de `task.get`; eventos em ordem cronológica. */
export interface TaskDetailResult { task: Task; events: TaskEvent[]; artifacts: TaskArtifact[]; threads: TaskThreadRef[]; usage_by_stage?: TaskStageUsage[] }
/** Resposta de `pipeline.status` (também o payload de `pipeline.status`). */
export interface PipelineStatus { max_concurrent: number; running: number; queued: number; active: string[] }
export interface TaskCreateParams {
  project_id: string; title: string; description?: string; base_branch?: string;
  priority?: TaskPriority; stage?: "backlog" | "todo";
  agent_config?: StageConfigs;
}
export interface TaskUpdateParams {
  id: string; title?: string; description?: string; base_branch?: string;
  priority?: TaskPriority; agent_config?: unknown;
}
export interface TaskMoveParams { id: string; stage: TaskStage; before_id?: string }
export interface DaemonNotification { method: string; params: any }
