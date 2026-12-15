import { Modal } from "./Modal";

export interface Confirmation { title: string; body: string; action: string; run: () => void }

/** Confirmação de uma ação sem volta. O foco começa no diálogo, não no botão que age. */
export function ConfirmDialog({ ask, onClose }: { ask: Confirmation; onClose: () => void }) {
  return (
    <Modal title={ask.title} onClose={onClose}>
      <p className="confirm-body">{ask.body}</p>
      <div className="row end">
        <button type="button" className="ghost" onClick={onClose}>Cancelar</button>
        <button type="button" className="danger" onClick={() => { ask.run(); onClose(); }}>{ask.action}</button>
      </div>
    </Modal>
  );
}
