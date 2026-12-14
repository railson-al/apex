import type { Commit } from "./protocol";

/** Traço de uma coluna a outra dentro de uma linha do gráfico. */
export interface Edge { from: number; to: number; lane: number }

export interface GraphRow {
  commit: Commit;
  /** Coluna do ponto deste commit. */
  col: number;
  /** Do topo da linha até o meio. */
  top: Edge[];
  /** Do meio da linha até a base. */
  bottom: Edge[];
  /** Colunas que seguem para a linha de baixo. */
  open: number[];
}

/**
 * Distribui commits (do mais novo ao mais antigo, em ordem topológica) em
 * colunas. Cada coluna espera um hash; o 1º pai herda a coluna do filho.
 */
export function layoutGraph(commits: Commit[]): GraphRow[] {
  const lanes: (string | null)[] = [];
  const claim = (hash: string) => {
    const found = lanes.indexOf(hash);
    if (found >= 0) return found;
    const free = lanes.indexOf(null);
    const i = free >= 0 ? free : lanes.length;
    lanes[i] = hash;
    return i;
  };
  return commits.map((commit) => {
    const waiting = lanes.slice();
    const col = claim(commit.hash);
    const top: Edge[] = [];
    const bottom: Edge[] = [];
    waiting.forEach((h, i) => {
      if (h === commit.hash) {
        top.push({ from: i, to: col, lane: i });
        lanes[i] = null;
      } else if (h) {
        top.push({ from: i, to: i, lane: i });
        bottom.push({ from: i, to: i, lane: i });
      }
    });
    lanes[col] = null;
    commit.parents.forEach((p, n) => {
      // o 1º pai segue na coluna do filho, mesmo que outra também o espere:
      // as duas se juntam nele, e o branch principal não sai do lugar
      if (n === 0) lanes[col] = p;
      const to = n === 0 ? col : claim(p);
      bottom.push({ from: col, to, lane: to });
    });
    while (lanes.length && lanes[lanes.length - 1] === null) lanes.pop();
    return { commit, col, top, bottom, open: lanes.flatMap((h, i) => (h ? [i] : [])) };
  });
}
