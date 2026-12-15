export interface Question { title: string; body: string; action: string }

type Pending = Question & { answer: (ok: boolean) => void };

/**
 * Confirmação do app. `window.confirm` não serve aqui: o plugin de diálogo do
 * Tauri o troca por uma versão assíncrona, e `!confirm(...)` nunca barra nada.
 */
let pending: Pending | null = null;
const listeners = new Set<() => void>();

function set(next: Pending | null) {
  pending = next;
  listeners.forEach((l) => l());
}

/** Pergunta e espera a resposta. Sem `ConfirmHost` na tela a resposta é não. */
export function confirmAction(q: Question): Promise<boolean> {
  if (!listeners.size) return Promise.resolve(false);
  pending?.answer(false);
  return new Promise((resolve) => {
    const me: Pending = { ...q, answer: (ok) => { if (pending === me) set(null); resolve(ok); } };
    set(me);
  });
}

export const getPending = () => pending;

export function subscribe(l: () => void) {
  listeners.add(l);
  return () => {
    listeners.delete(l);
    if (!listeners.size) pending?.answer(false);
  };
}
