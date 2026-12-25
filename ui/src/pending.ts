// O que está em espera: as perguntas que só a pessoa responde, os avisos por ler e os downloads em curso. Sem React nem Tauri,
// para ui/test conferir as regras sem abrir a tela.
import { plural } from './lang.ts';
import type { Arrange, Outcome } from './types';

export interface OpenOptions { arrange?: Arrange | null; acceptCountry?: boolean; headless?: boolean; light?: boolean; password?: string | null; /** Abre este conjunto; sem ids, ele inteiro. */ kit?: string }

/** Um link de outro programa e o perfil escolhido para ele. */
export interface Link { id: string; url: string; always: boolean }

/** Perfis abertos em grade em que alguém ainda espera uma resposta. */
export interface Grid { ids: string[]; arrange: Arrange; waiting: Set<string>; /** Alguém abriu depois de a grade ser feita. */ late: boolean }

/** Perfis que não abriram porque falta uma resposta: aceitar o país novo do proxy ou digitar a senha. */
export interface Question { key: number; kind: 'country' | 'password'; ids: string[]; options: OpenOptions; grid?: Grid; /** O que abrir neles. */ link?: Link }

const what = ({ kind, ids, options, grid, link }: Question) => JSON.stringify([kind, ids, options, grid?.ids, link]);

/** Entra no fim da fila, para nunca trocar a que está na tela. Dois cliques em Abrir não fazem a mesma pergunta duas vezes. */
export const ask = (queue: Question[], q: Question) => (queue.some((x) => what(x) === what(q)) ? queue : [...queue, q]);

/** Tira estes perfis da pergunta, e a pergunta quando não sobra ninguém. */
export const answered = (queue: Question[], key: number, ids: string[]) =>
  queue.map((q) => (q.key === key ? { ...q, ids: q.ids.filter((id) => !ids.includes(id)) } : q)).filter((q) => q.ids.length > 0);

/** O que cada perfil respondeu ao pedido de abrir: os que esperam por uma pergunta, e os que já acabaram, abertos ou não. */
export function sorted(outcomes: Outcome[]) {
  const ids = (locked: boolean) => outcomes.filter((o) => (o.countryChanged || o.locked) && o.locked === locked).map((o) => o.profileId);
  return { country: ids(false), password: ids(true), done: outcomes.filter((o) => !o.countryChanged && !o.locked) };
}

/** O que dizer dos que não abriram. Fechar antes de abrir é desistir, e não uma falha. */
export function problem(done: Outcome[]): string | null {
  const failed = done.filter((o) => !o.ok && !o.gaveUp);
  if (failed.length < 2) return failed[0]?.error ?? null;
  const reasons = [...new Set(failed.map((f) => f.error))];
  return plural(failed.length, '{n} perfil não abriu. {reasons}', '{n} perfis não abriram. {reasons}', { reasons: `${reasons.slice(0, 3).join(' · ')}${reasons.length > 3 ? ' …' : ''}` });
}

/** O link que está na tela fica até ser respondido: trocado por outro igual, o clique o levaria ao perfil errado. */
export const nextLink = (shown: string | null, waiting: string[], asking: boolean) => (shown && waiting.includes(shown) ? shown : asking ? null : waiting[0] ?? null);

/** Uma pergunta aparece no lugar da anterior: o segundo clique de um duplo não pode responder a ela. */
export const calm = (since: number, now: number) => now - since > 500;

/** Esc fecha só o diálogo da frente. Numa busca com texto, o primeiro Esc é do campo: o navegador o usa para limpar. */
export const closesOnEscape = (e: Pick<KeyboardEvent, 'key' | 'isComposing' | 'defaultPrevented'>, front: boolean, search: string) => e.key === 'Escape' && !e.isComposing && !e.defaultPrevented && front && !search;

/** Estes já têm resposta. Devolve se é hora de refazer a grade: ninguém mais espera, e alguém abriu fora dela. */
export function settle(grid: Grid, ids: string[], opened: string[]) {
  ids.forEach((id) => grid.waiting.delete(id));
  grid.late ||= opened.length > 0;
  return grid.late && grid.waiting.size === 0;
}

/** `answer`: erro de algo que a pessoa acabou de pedir. */
export interface Toast { id: number; ok: boolean; text: string; stay?: boolean; answer?: boolean }

/** Um aviso de sucesso substitui o anterior; erros se acumulam até serem lidos. */
export const pushed = (toasts: Toast[], toast: Toast) => [...toasts.filter((x) => (!x.ok || x.stay) && x.text !== toast.text).slice(-3), toast];
/** Quem tenta de novo já leu os erros que estavam na tela, os de antes do `id`. */
export const readUntil = (toasts: Toast[], id: number) => toasts.filter((x) => !x.answer || x.id >= id);

/** A tela vai recarregar para trocar de língua? Então guarda os avisos que ainda esperam ser lidos. Uma vez por troca: se a língua não pegar, a tela fica na que carregou, em vez de recarregar sem parar. */
export function swaps(session: Pick<Storage, 'getItem' | 'setItem'>, from: string, to: string, toasts: Toast[]) {
  const swap = `${from}>${to}`;
  if (from === to || session.getItem('lingua') === swap) return false;
  session.setItem('lingua', swap);
  session.setItem('avisos', JSON.stringify(toasts.filter((x) => !x.ok || x.stay)));
  return true;
}

/** Os avisos guardados antes de a tela recarregar. */
export function keptToasts(session: Pick<Storage, 'getItem' | 'removeItem'>): Toast[] {
  const toasts: Toast[] = JSON.parse(session.getItem('avisos') ?? '[]');
  session.removeItem('avisos');
  return toasts.map((x, i) => ({ ...x, id: i + 1 }));
}

/** Enquanto a chave existe, o download está em curso. Sem porcentagem, ele acabou, dando certo ou não. */
export function progress(downloads: Record<string, number>, { version, percent }: { version: string; percent: number | null }) {
  const next = { ...downloads };
  if (percent === null) delete next[version];
  else next[version] = percent;
  return next;
}

/** A porcentagem do primeiro destes que estiver em curso. */
export function going(downloads: Record<string, number>, keys: string[]) {
  const key = keys.find((k) => k in downloads);
  return key === undefined ? null : downloads[key];
}

/** O motor escolhido no perfil não está mais aqui. Sem uma opção para ele, o seletor mostraria o padrão. */
export const lostEngine = (engines: { id: string }[], id: string | null) => (id && !engines.some((e) => e.id === id) ? id : null);
