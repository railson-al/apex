import type {
  AccountId,
  Account,
  AccountColor,
  AccountUsage,
  AccountKind,
  BoardConfig,
  Branches,
  ChangeKind,
  CoreEvent,
  DataUsage,
  DirEntry,
  FileDiff,
  GitStatus,
  Item,
  NewTask,
  NewThread,
  Permission,
  PermissionDecision,
  ProgramUpdate,
  Project,
  ProjectId,
  PullRequest,
  Provider,
  RequestId,
  Selection,
  Settings,
  Snapshot,
  Stage,
  TerminalId,
  Thread,
  ThreadId,
} from "../types";

export type { ChangeKind };

/**
 * One method per engine command (plan, "API do motor"). The Tauri command name is the snake_case
 * of the method name. Commands reject with the engine's error; callers show it with `reportError`.
 */
export interface Backend {
  snapshot(): Promise<Snapshot>;
  /** Items of a thread, `limit` of them ending right before `beforeSeq` (null = the newest). Ascending by seq. */
  threadItems(threadId: ThreadId, beforeSeq: number | null, limit: number): Promise<Item[]>;

  addProject(path: string): Promise<Project>;
  trustProject(id: ProjectId): Promise<void>;
  removeProject(id: ProjectId): Promise<void>;
  /** Null allows every account. */
  setAllowedAccounts(id: ProjectId, accounts: AccountId[] | null): Promise<void>;

  /** `key` is only for `api_key` accounts and goes straight to the OS keychain. */
  connectAccount(provider: Provider, kind: AccountKind, name: string, key?: string): Promise<Account>;
  /** Types the key again after `key_missing`; it goes straight to the OS keychain. */
  setAccountKey(id: AccountId, key: string): Promise<void>;
  /** Login again in a subscription account that lost it. */
  loginAccount(id: AccountId): Promise<void>;
  cancelLogin(id: AccountId): Promise<void>;
  setAccountSlots(id: AccountId, slots: number): Promise<void>;
  /** Nickname (trimmed, 1 to 60 characters) and color (null = none) of an account. */
  updateAccount(id: AccountId, name: string, color: AccountColor | null): Promise<void>;
  disconnectAccount(id: AccountId): Promise<void>;

  /** Branches of the project folder for the new-thread bar. Reads the repository only (no network); resolves with `isRepo: false` for a folder that is not one. */
  listBranches(projectId: ProjectId): Promise<Branches>;
  createThread(thread: NewThread): Promise<Thread>;
  sendMessage(threadId: ThreadId, text: string): Promise<void>;
  stopThread(id: ThreadId): Promise<void>;
  deleteThread(id: ThreadId): Promise<void>;
  setThreadSelection(id: ThreadId, selection: Selection): Promise<void>;
  setThreadPermission(id: ThreadId, permission: Permission): Promise<void>;
  answerPermission(threadId: ThreadId, requestId: RequestId, decision: PermissionDecision): Promise<void>;

  createTask(task: NewTask): Promise<Thread>;
  moveTask(id: ThreadId, stage: Stage, position?: number): Promise<void>;
  approvePlan(id: ThreadId): Promise<void>;
  /** Review stopped the task after too many rounds: take it on as if it had approved. The PR lists what the review still held against it. Rejects in any other state. */
  approveReview(id: ThreadId): Promise<void>;
  requestPlanChange(id: ThreadId, text: string): Promise<void>;
  returnTask(id: ThreadId, text?: string): Promise<void>;
  mergePr(id: ThreadId): Promise<void>;
  resumeThread(id: ThreadId): Promise<void>;

  /** Tells the engine which thread is on screen, so it only watches that folder. Null = none. */
  openThread(id: ThreadId | null): Promise<void>;
  gitStatus(id: ThreadId): Promise<GitStatus>;
  fileDiff(id: ThreadId, path: string): Promise<FileDiff>;
  commit(id: ThreadId, message: string): Promise<void>;
  /** One folder level at a time; `path` is relative to the thread folder ("" = root). */
  listDir(id: ThreadId, path: string): Promise<DirEntry[]>;
  prRefresh(id: ThreadId): Promise<PullRequest | null>;
  prFileDiff(id: ThreadId, path: string): Promise<FileDiff>;

  terminalOpen(threadId: ThreadId, cols: number, rows: number): Promise<TerminalId>;
  terminalWrite(id: TerminalId, data: string): Promise<void>;
  terminalResize(id: TerminalId, cols: number, rows: number): Promise<void>;
  terminalClose(id: TerminalId): Promise<void>;

  updateSettings(settings: Settings): Promise<void>;
  /** `projectId` null edits the default rules; `board` null removes a project's own rules. */
  updateBoard(projectId: ProjectId | null, board: BoardConfig | null): Promise<void>;
  dataUsage(): Promise<DataUsage>;
  cleanWorktrees(): Promise<void>;
  exportData(path: string): Promise<void>;
  deleteAllData(): Promise<void>;
  /** Opens the folder with the app's logs in the file manager. */
  openLogsDir(): Promise<void>;

  /**
   * How much of a subscription is used. Asks the official program, so call it when the user looks, never on a timer.
   * An empty `windows` means the provider does not say. Rejects for an API-key account and for one that is not logged in.
   */
  accountUsage(id: AccountId): Promise<AccountUsage>;
  /** Asks the programs again which models each connected account has (every provider when null). Resolves when all answered. */
  refreshModels(provider: Provider | null): Promise<void>;
  /**
   * Runs the official updater of a provider's program (it checks and installs in one step), then reads the versions and
   * the models again. Rejects while an agent of the provider works, while another update of it runs, and when the updater fails.
   */
  updateProgram(provider: Provider): Promise<ProgramUpdate>;

  /** Events as the engine emits them. Returns the unsubscribe function. */
  subscribe(callback: (event: CoreEvent) => void): () => void;
}

/** Every method name, for the forwarding proxy and for the test that checks the demo backend. */
export const BACKEND_METHODS = [
  "snapshot", "threadItems", "addProject", "trustProject", "removeProject", "setAllowedAccounts",
  "connectAccount", "setAccountKey", "loginAccount", "cancelLogin", "setAccountSlots", "updateAccount", "disconnectAccount",
  "listBranches", "createThread", "sendMessage", "stopThread", "deleteThread", "setThreadSelection", "setThreadPermission", "answerPermission",
  "createTask", "moveTask", "approvePlan", "approveReview", "requestPlanChange", "returnTask", "mergePr", "resumeThread",
  "openThread", "gitStatus", "fileDiff", "commit", "listDir", "prRefresh", "prFileDiff",
  "terminalOpen", "terminalWrite", "terminalResize", "terminalClose",
  "updateSettings", "updateBoard", "dataUsage", "cleanWorktrees", "exportData", "deleteAllData", "openLogsDir",
  "accountUsage", "refreshModels", "updateProgram",
  "subscribe",
] as const satisfies readonly (keyof Backend)[];
