/** Quantas colunas a grade terá num monitor. A mesma conta de `grid` em `crates/core/src/layout.rs`: 0 escolhe a que deixa cada janela mais perto de 4:3. */
export function gridColumns(n: number, columns: number, area: { w: number; h: number }) {
  if (columns > 0 || n < 2) return Math.max(1, Math.min(columns || 1, n));
  let best = { cols: 1, off: Infinity };
  for (let cols = 1; cols <= n; cols++) {
    const off = Math.abs(Math.log((area.w / cols) / (area.h / Math.ceil(n / cols)) / (4 / 3)));
    if (off < best.off - 1e-6) best = { cols, off };
  }
  return best.cols;
}

/** A janela principal: a que já comanda; senão a escolhida, se continua na lista; senão a primeira que está à vista. */
export const leader = ({ syncing, chosen, ids, onScreen }: { syncing?: string; chosen: string; ids: string[]; onScreen: string[] }) => syncing ?? (ids.includes(chosen) ? chosen : (onScreen[0] ?? ids[0]));
