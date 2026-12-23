import assert from 'node:assert/strict';
import { test } from 'node:test';
import { answered, ask, going, keptToasts, lostEngine, progress, settle, swaps, type Grid, type Question } from '../src/pending.ts';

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
