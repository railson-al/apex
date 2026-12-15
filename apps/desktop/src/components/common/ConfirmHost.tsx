import { useSyncExternalStore } from "react";
import { getPending, subscribe } from "../../lib/confirm";
import { ConfirmDialog } from "./ConfirmDialog";

/** Mostra as perguntas feitas por `confirmAction`. Um por app. */
export function ConfirmHost() {
  const q = useSyncExternalStore(subscribe, getPending);
  // a resposta afirmativa vem antes do fechamento, que responderia "não"
  return q && <ConfirmDialog ask={{ ...q, run: () => q.answer(true) }} onClose={() => q.answer(false)} />;
}
