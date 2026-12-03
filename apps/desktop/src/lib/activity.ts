import { useSyncExternalStore } from "react";
import type { Api } from "./api";
import { M, type AgentEvent, type Thread } from "./protocol";

/**
 * Atividade dos agentes por thread, derivada dos eventos ao vivo do daemon.
 * Fica fora do React para valer para todas as worktrees, não só a aberta.
 */
export type ActivityStatus =
  | "attention"   // precisa de resposta humana (erro ou pergunta no fim do turno)
  | "background"  // trabalhando com subagente / processo em segundo plano
  | "working"     // turno em andamento
  | "done"        // turno concluído e ainda não visto
  | "idle";

interface ThreadActivity { background: boolean; tail: string; unseen: boolean; question: boolean; failed: boolean }

const PRIORITY: ActivityStatus[] = ["attention", "background", "working", "done", "idle"];

export const STATUS_LABEL: Record<ActivityStatus, string> = {
  attention: "Precisa da sua resposta",
  background: "Subagente ou processo em segundo plano",
  working: "Trabalhando",
  done: "Concluído",
  idle: "Sem atividade",
};

/** Ferramentas que disparam subagentes ou processos em background. */
export function isBackgroundTool(name: string, input: string): boolean {
  return /^(task|agent|spawn_agent|subagent)$/i.test(name) || /"run_in_background"\s*:\s*true/.test(input);
}

/** Heurística: o turno terminou com uma pergunta ao usuário. */
export function endsWithQuestion(text: string): boolean {
  return /\?\s*[`*_)\]]*\s*$/.test(text);
}

const acts = new Map<string, ThreadActivity>();
const listeners = new Set<() => void>();
let version = 0;
let viewing: string | null = null;

function get(id: string): ThreadActivity {
  let a = acts.get(id);
  if (!a) acts.set(id, (a = { background: false, tail: "", unseen: false, question: false, failed: false }));
  return a;
}
function changed() {
  version++;
  listeners.forEach((l) => l());
}

export function handleNotification(method: string, params: any) {
  if (method === M.EV_THREAD_EVENT) {
    const a = get(params.thread_id);
    const ev = params.event as AgentEvent;
    if (ev.type === "text") a.tail = (a.tail + ev.text).slice(-400);
    else if (ev.type === "tool_use" && !a.background && isBackgroundTool(ev.name, ev.input)) {
      a.background = true;
      changed();
    } else if (ev.type === "error") a.failed = true;
  } else if (method === M.EV_THREAD_STATE) {
    const a = get(params.thread_id);
    if (params.state === "running") Object.assign(a, { background: false, tail: "", unseen: false, question: false, failed: false });
    else {
      a.background = false;
      a.failed ||= params.state === "error";
      a.question = endsWithQuestion(a.tail);
      a.unseen = viewing !== params.thread_id;
    }
    changed();
  }
}

/** Liga o store às notificações do daemon. Retorna a função de desligar. */
export function installActivity(api: Api): () => void {
  return api.onNotification((n) => handleNotification(n.method, n.params));
}

/** Marca a thread como aberta na tela (limpa o "concluído" e o "precisa de resposta" já visto). */
export function setViewing(id: string | null) {
  viewing = id;
  const a = id ? acts.get(id) : undefined;
  if (a && (a.unseen || a.question || a.failed)) {
    Object.assign(a, { unseen: false, question: false, failed: false });
    changed();
  }
}

export function threadStatus(t: Pick<Thread, "id" | "state">): ActivityStatus {
  const a = acts.get(t.id);
  if (t.state === "running") return a?.background ? "background" : "working";
  if (a?.failed || a?.question) return "attention";
  if (t.state === "error" && t.id !== viewing && !a) return "attention";
  return a?.unseen ? "done" : "idle";
}

/** Status agregado: o mais urgente entre as threads. */
export function aggregateStatus(threads: Pick<Thread, "id" | "state">[]): ActivityStatus {
  let best = PRIORITY.length - 1;
  for (const t of threads) best = Math.min(best, PRIORITY.indexOf(threadStatus(t)));
  return PRIORITY[best];
}

/** Re-renderiza quando a atividade muda. */
export function useActivityVersion(): number {
  return useSyncExternalStore(
    (l) => { listeners.add(l); return () => listeners.delete(l); },
    () => version,
  );
}

/** Só para testes. */
export function resetActivity() {
  acts.clear();
  viewing = null;
  changed();
}
