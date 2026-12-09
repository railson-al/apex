import { useEffect, useState } from "react";
import { useApi } from "../../lib/api";
import { M } from "../../lib/protocol";

/**
 * Branch base: select com as branches do repositório (`git.branches`; a atual vem primeiro).
 * Sem lista (vazia ou erro), vira um campo de texto livre. Sem valor, pré-seleciona a primeira.
 */
export function BranchPicker({ root, value, onChange, id }: {
  root: string | null; value: string; onChange: (v: string) => void; id: string;
}) {
  const api = useApi();
  const [branches, setBranches] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setBranches(null);
    setError(null);
    if (!root) {
      setBranches([]);
      return;
    }
    api.call<string[]>(M.GIT_BRANCHES, { root }).then(
      (list) => alive && setBranches(list),
      (e) => {
        if (!alive) return;
        setError(String(e));
        setBranches([]);
      },
    );
    return () => {
      alive = false;
    };
  }, [api, root]);

  useEffect(() => {
    if (branches?.length && !value) onChange(branches[0]);
  }, [branches, value, onChange]);

  if (branches === null) {
    return <select id={id} disabled><option>Carregando branches…</option></select>;
  }
  if (branches.length === 0) {
    return (
      <>
        <input id={id} value={value} placeholder="ex.: main" onChange={(e) => onChange(e.target.value)} />
        {error && <span className="task-hint">Não foi possível listar as branches; digite o nome.</span>}
      </>
    );
  }
  const options = value && !branches.includes(value) ? [value, ...branches] : branches;
  return (
    <select id={id} value={value} onChange={(e) => onChange(e.target.value)}>
      {options.map((b) => <option key={b} value={b}>{b}</option>)}
    </select>
  );
}
