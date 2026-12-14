import { confirmDiscard } from "./unsaved";

/** Subconjunto de `Window` do Tauri usado pelo guard (facilita testes). */
export interface ClosableWindow {
  onCloseRequested(handler: (e: { preventDefault(): void }) => void | Promise<void>): Promise<() => void>;
}

/**
 * Ao fechar a janela com alterações não salvas, pede confirmação; se o usuário
 * recusar, a janela continua aberta. Retorna a função para remover o guard.
 */
export function installCloseGuard(win: ClosableWindow, confirmFn: typeof confirmDiscard = confirmDiscard) {
  return win.onCloseRequested(async (e) => {
    // o Tauri espera esta promessa antes de decidir se fecha
    if (!(await confirmFn({ title: "Fechar o Asaf?", action: "Fechar mesmo assim" }))) e.preventDefault();
  });
}

/** Instala o guard na janela atual do Tauri (no-op fora do Tauri). */
export function installTauriCloseGuard(): () => void {
  let unlisten: (() => void) | undefined;
  let disposed = false;
  import("@tauri-apps/api/window")
    .then(({ getCurrentWindow }) => installCloseGuard(getCurrentWindow()))
    .then((u) => {
      if (disposed) u();
      else unlisten = u;
    })
    .catch((e) => console.error("falha ao instalar o aviso de fechamento", e));
  return () => {
    disposed = true;
    unlisten?.();
  };
}
