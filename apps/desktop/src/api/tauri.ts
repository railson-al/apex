import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backend } from "./backend";

/**
 * Real backend: every call is a Tauri command named after the engine command (snake_case) and
 * events arrive on the "core-event" channel. Argument names are camelCase here; Tauri maps them
 * to the snake_case parameters of the Rust command.
 */
export function createTauriBackend(): Backend {
  return {
    snapshot: () => invoke("snapshot"),
    threadItems: (threadId, beforeSeq, limit) => invoke("thread_items", { threadId, beforeSeq, limit }),

    addProject: (path) => invoke("add_project", { path }),
    trustProject: (id) => invoke("trust_project", { id }),
    removeProject: (id) => invoke("remove_project", { id }),
    setAllowedAccounts: (id, accounts) => invoke("set_allowed_accounts", { id, accounts }),

    connectAccount: (provider, kind, name, key) => invoke("connect_account", { provider, kind, name, key }),
    setAccountKey: (id, key) => invoke("set_account_key", { id, key }),
    loginAccount: (id) => invoke("login_account", { id }),
    cancelLogin: (id) => invoke("cancel_login", { id }),
    setAccountSlots: (id, slots) => invoke("set_account_slots", { id, slots }),
    updateAccount: (id, name, color) => invoke("update_account", { id, name, color }),
    disconnectAccount: (id) => invoke("disconnect_account", { id }),

    listBranches: (projectId) => invoke("list_branches", { projectId }),
    createThread: (thread) => invoke("create_thread", { thread }),
    sendMessage: (threadId, text) => invoke("send_message", { threadId, text }),
    stopThread: (id) => invoke("stop_thread", { id }),
    deleteThread: (id) => invoke("delete_thread", { id }),
    setThreadSelection: (id, selection) => invoke("set_thread_selection", { id, selection }),
    setThreadPermission: (id, permission) => invoke("set_thread_permission", { id, permission }),
    answerPermission: (threadId, requestId, decision) =>
      invoke("answer_permission", { threadId, requestId, decision }),

    createTask: (task) => invoke("create_task", { task }),
    moveTask: (id, stage, position) => invoke("move_task", { id, stage, position }),
    approvePlan: (id) => invoke("approve_plan", { id }),
    approveReview: (id) => invoke("approve_review", { id }),
    requestPlanChange: (id, text) => invoke("request_plan_change", { id, text }),
    returnTask: (id, text) => invoke("return_task", { id, text }),
    mergePr: (id) => invoke("merge_pr", { id }),
    resumeThread: (id) => invoke("resume_thread", { id }),

    openThread: (id) => invoke("open_thread", { id }),
    gitStatus: (id) => invoke("git_status", { id }),
    fileDiff: (id, path) => invoke("file_diff", { id, path }),
    commit: (id, message) => invoke("commit", { id, message }),
    listDir: (id, path) => invoke("list_dir", { id, path }),
    prRefresh: (id) => invoke("pr_refresh", { id }),
    prFileDiff: (id, path) => invoke("pr_file_diff", { id, path }),

    terminalOpen: (threadId, cols, rows) => invoke("terminal_open", { threadId, cols, rows }),
    terminalWrite: (id, data) => invoke("terminal_write", { id, data }),
    terminalResize: (id, cols, rows) => invoke("terminal_resize", { id, cols, rows }),
    terminalClose: (id) => invoke("terminal_close", { id }),

    updateSettings: (settings) => invoke("update_settings", { settings }),
    updateBoard: (projectId, board) => invoke("update_board", { projectId, board }),
    dataUsage: () => invoke("data_usage"),
    cleanWorktrees: () => invoke("clean_worktrees"),
    exportData: (path) => invoke("export_data", { path }),
    deleteAllData: () => invoke("delete_all_data"),
    openLogsDir: () => invoke("open_logs_dir"),
    accountUsage: (id) => invoke("account_usage", { id }),
    refreshModels: (provider) => invoke("refresh_models", { provider }),
    updateProgram: (provider) => invoke("update_program", { provider }),

    subscribe(callback) {
      // `listen` is async; an unsubscribe that arrives first must still win.
      let stop: (() => void) | null = null;
      let cancelled = false;
      void listen<Parameters<typeof callback>[0]>("core-event", (e) => callback(e.payload)).then((fn) => {
        if (cancelled) fn();
        else stop = fn;
      });
      return () => {
        cancelled = true;
        stop?.();
      };
    },
  };
}
