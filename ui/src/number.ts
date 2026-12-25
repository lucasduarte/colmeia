// Os números que a pessoa digita. Sem React, para ui/test conferir cada tecla sem abrir a tela.
import { locale } from './lang.ts';

export interface Limits { min?: number; max?: number; whole?: boolean }
const within = (n: number, { min = -Infinity, max = Infinity }: Limits) => Math.min(max, Math.max(min, n));

export const num = (v: string) => (v.trim() === '' || Number.isNaN(+v) ? null : +v);

/** O número como o campo o mostra; com casas decimais, o separador é o da língua. */
export const shown = (v: number, decimal = true) => (decimal ? String(v).replace('.', (0.5).toLocaleString(locale())[1]) : String(v));
/** O número escrito, dentro dos limites. `null` enquanto não há um, como logo depois do "-". */
export function read(text: string, limits: Limits = {}) {
  const n = parseFloat(text.replace(',', '.'));
  return Number.isNaN(n) ? null : within(limits.whole ? Math.round(n) : n, limits);
}
/** Depois de uma tecla: o texto fica como a pessoa o deixou, e o valor só muda quando há um número. */
export const typed = (text: string, value: number, limits?: Limits) => ({ text, value: read(text, limits) ?? value });
/** O texto do campo quando o valor muda. O que a pessoa escreveu fica enquanto diz o mesmo número. */
export const kept = (text: string, value: number, limits?: Limits, decimal?: boolean) => (read(text, limits) === value ? text : shown(value, decimal));
/** As setas somam o passo e param no limite. */
export const nudge = (text: string, value: number, by: number, limits: Limits = {}) => within((read(text, limits) ?? value) + by, limits);

/** Latitude ou longitude. Aceita vírgula ou ponto; o campo de número do navegador engole a vírgula. */
export function readDegrees(text: string, max: number) {
  const n = num(text.replace(',', '.'));
  return n !== null && Math.abs(n) <= max ? n : null;
}
