import assert from 'node:assert/strict';
import { test } from 'node:test';
import { answered, ask, calm, closesOnEscape, going, keptToasts, lostEngine, nextLink, problem, progress, pushed, readUntil, settle, sorted, swaps, type Grid, type Question, type Toast } from '../src/pending.ts';
import type { Outcome } from '../src/types.ts';

const arrange = { mode: 'grid' as const, monitors: [], columns: 0, gap: 6 };
const question = (key: number, ids: string[], more: Partial<Question> = {}): Question => ({ key, kind: 'country', ids, options: {}, ...more });

test('a pergunta de outro perfil não troca a que está na tela', () => {
  let queue = ask(ask([], question(1, ['a'])), question(2, ['b']));
  assert.deepEqual(queue.map((q) => q.ids), [['a'], ['b']]);
  queue = answered(queue, 1, ['a']);
  assert.deepEqual(queue.map((q) => q.ids), [['b']]);
  assert.deepEqual(answered(queue, 1, ['b']).length, 1, 'uma resposta atrasada valeu para a pergunta seguinte');
});

test('cada senha responde por um perfil, e o resto continua esperando', () => {
  const queue = answered([question(1, ['a', 'b', 'c'], { kind: 'password' })], 1, ['a']);
  assert.deepEqual(queue[0].ids, ['b', 'c']);
  assert.equal(answered(queue, 1, ['b', 'c']).length, 0);
});

test('dois cliques em Abrir fazem uma pergunta só', () => {
  const queue = ask([], question(1, ['a']));
  assert.equal(ask(queue, question(2, ['a'])).length, 1);
  assert.equal(ask(queue, question(2, ['a'], { options: { headless: true } })).length, 2);
  assert.equal(ask(queue, question(2, ['a'], { link: { id: 'a', url: 'https://x.com/', always: false } })).length, 2);
});

test('a grade é refeita com todos, e só depois da última resposta', () => {
  const grid = (): Grid => ({ ids: ['a', 'b', 'c', 'd'], arrange, waiting: new Set(['c', 'd']), late: false });
  const both = grid();
  assert.equal(settle(both, ['c'], ['c']), false, 'as janelas tomariam o foco de quem ainda digita a outra senha');
  assert.equal(settle(both, ['d'], ['d']), true);
  const skipped = grid();
  settle(skipped, ['c'], ['c']);
  assert.equal(settle(skipped, ['d'], []), true, 'pular o último não deixa o que abriu por cima da grade');
  const none = grid();
  assert.equal(settle(none, ['c', 'd'], []), false, 'ninguém abriu: a grade já está pronta');
});

test('um download que acaba, bem ou mal, some da lista', () => {
  const during = progress({ perfis: 10 }, { version: 'leve', percent: 43 });
  assert.equal(going(during, ['leve']), 43);
  assert.equal(going(progress(during, { version: 'leve', percent: 0 }), ['leve']), 0, 'o começo também é estar em curso');
  assert.deepEqual(progress(during, { version: 'leve', percent: null }), { perfis: 10 });
  assert.equal(going(during, ['cft-1', '1']), null);
});

test('o motor que não está instalado não aparece como o padrão', () => {
  const engines = [{ id: 'brave' }];
  assert.equal(lostEngine(engines, 'cft-150'), 'cft-150');
  assert.equal(lostEngine(engines, 'brave'), null);
  assert.equal(lostEngine(engines, null), null);
});

const storage = () => {
  const kept = new Map<string, string>();
  return { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, text: string) => { kept.set(key, text); }, removeItem: (key: string) => { kept.delete(key); } };
};

test('os avisos por ler atravessam a troca de língua, uma vez', () => {
  const session = storage();
  assert.equal(swaps(session, 'pt', 'en', [{ id: 4, ok: true, text: 'Salvo' }, { id: 7, ok: true, text: '3 perfis restaurados.', stay: true }, { id: 9, ok: false, text: 'Não abriu', answer: true }]), true);
  assert.deepEqual(keptToasts(session), [{ id: 1, ok: true, text: '3 perfis restaurados.', stay: true }, { id: 2, ok: false, text: 'Não abriu', answer: true }]);
  assert.deepEqual(keptToasts(session), []);
});

test('se a língua não pegar, a tela não recarrega sem parar', () => {
  const session = storage();
  assert.equal(swaps(session, 'pt', 'pt', []), false);
  assert.deepEqual([swaps(session, 'pt', 'en', []), swaps(session, 'pt', 'en', [])], [true, false]);
  assert.deepEqual([swaps(session, 'en', 'pt', []), swaps(session, 'pt', 'en', [])], [true, true], 'ir e voltar são trocas diferentes');
});

const outcome = (profileId: string, more: Partial<Outcome> = {}): Outcome => ({ profileId, ok: false, error: '', countryChanged: false, locked: false, gaveUp: false, ...more });

test('cada perfil que não abriu vira a pergunta certa ou um erro, e desistir não é erro', () => {
  const { country, password, done } = sorted([outcome('a', { ok: true }), outcome('b', { countryChanged: true, error: 'país' }), outcome('c', { locked: true, error: 'senha' }), outcome('d', { locked: true, countryChanged: true }), outcome('e', { gaveUp: true, error: 'a abertura foi cancelada' })]);
  assert.deepEqual([country, password, done.map((o) => o.profileId)], [['b'], ['c', 'd'], ['a', 'e']], 'cada um num lugar só');
  const said = (...errors: string[]) => problem([outcome('a', { ok: true }), outcome('z', { gaveUp: true, error: 'desistiu' }), ...errors.map((error, i) => outcome(`${i}`, { error }))]);
  assert.deepEqual([problem([]), said(), said('sem rede')], [null, null, 'sem rede']);
  assert.equal(said('sem rede', 'sem rede', 'sem disco'), '3 perfis não abriram. sem rede · sem disco');
  assert.equal(said('a', 'b', 'c', 'a', 'd'), '5 perfis não abriram. a · b · c …');
});

// Outra pergunta entrava no lugar da que estava na tela: o clique respondia por outro perfil, e o segundo de um duplo, à seguinte.
test('a pergunta que está na tela não é trocada por outra que chega depois', () => {
  assert.equal(nextLink(null, ['1'], false), '1');
  assert.deepEqual([nextLink('1', ['1', '2'], false), nextLink('1', ['2', '1'], false), nextLink('1', ['2', '1'], true)], ['1', '1', '1']);
  assert.deepEqual([nextLink('1', ['2', '3'], false), nextLink('1', [], false)], ['2', null], 'respondida, vem a próxima');
  assert.equal(nextLink('1', ['2'], true), null, 'a pergunta de quem não abriu vem antes de outro link');
  assert.deepEqual([calm(1000, 1000), calm(1000, 1499), calm(1000, 1501)], [false, false, true]);
});

const toast = (id: number, ok: boolean, text: string, more: Partial<Toast> = {}): Toast => ({ id, ok, text, ...more });

// Um aviso de sucesso apagava um erro que a pessoa ainda não tinha lido.
test('um sucesso não apaga um erro por ler, e tentar de novo só limpa a resposta anterior', () => {
  const shown = (...toasts: Toast[]) => toasts.reduce(pushed, []).map((x) => x.id);
  assert.deepEqual(shown(toast(1, false, 'Não abriu'), toast(2, true, 'Salvo')), [1, 2]);
  assert.deepEqual(shown(toast(1, true, 'Salvo'), toast(2, true, 'Apagado')), [2]);
  assert.deepEqual(shown(toast(1, true, 'Lembrete', { stay: true }), toast(2, true, 'Apagado')), [1, 2]);
  assert.deepEqual(shown(toast(1, false, 'Não abriu'), toast(2, false, 'Sem rede'), toast(3, false, 'Não abriu')), [2, 3]);
  assert.deepEqual(shown(...[1, 2, 3, 4, 5, 6].map((id) => toast(id, false, `erro ${id}`))), [3, 4, 5, 6]);
  // 1 e 4 vieram de outra coisa; 5 chegou depois de a pessoa tentar de novo.
  const waiting = [toast(1, false, 'a'), toast(2, false, 'b', { answer: true }), toast(3, true, 'c', { stay: true }), toast(4, false, 'd'), toast(5, false, 'e', { answer: true })];
  assert.deepEqual(readUntil(waiting, 5).map((x) => x.id), [1, 3, 4, 5]);
});

// Esc fechava todos os diálogos abertos, ou o de trás, e perdia o que se digitava.
test('só o diálogo da frente responde ao Esc', () => {
  const closes = (more = {}, front = true, search = '') => closesOnEscape({ key: 'Escape', isComposing: false, defaultPrevented: false, ...more }, front, search);
  assert.equal(closes(), true);
  assert.deepEqual([closes({}, false), closes({ isComposing: true }), closes({ defaultPrevented: true }), closes({}, true, 'ana'), closes({ key: 'Enter' })], Array(5).fill(false));
});
