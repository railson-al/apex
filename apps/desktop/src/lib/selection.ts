import type { Project } from "./protocol";

/** Worktree selecionada na barra lateral (escopo das threads e do painel direito). */
export interface Selection { project: Project; worktree: string }
