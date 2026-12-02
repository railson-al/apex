/**
 * Registro global de edições não salvas. O editor marca/desmarca; qualquer ação
 * que desmontaria um editor sujo (trocar de arquivo ou de worktree) pede confirmação.
 */
const dirty = new Set<string>();

export function setDirty(key: string, isDirty: boolean) {
  if (isDirty) dirty.add(key);
  else dirty.delete(key);
}

export function hasUnsaved(): boolean {
  return dirty.size > 0;
}

/** `true` se pode prosseguir (não há alterações ou o usuário aceitou descartar). */
export function confirmDiscard(what = "Há alterações não salvas no editor."): boolean {
  if (!hasUnsaved()) return true;
  if (!confirm(`${what} Descartar?`)) return false;
  dirty.clear();
  return true;
}
