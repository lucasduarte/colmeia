import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { LANGS, setLang, type Lang } from '../src/lang.ts';
import { become, blocksOf, byText, calls, canBecome, COMPARE, count, gaps, GROUPS, inside, KEYS, loose, make, missing, move, nameOf, names, paced, pause, pauses, pauseTime, retimed, slot, standing, withIds } from '../src/steps.ts';
import { TEMPLATES } from '../src/templates.ts';
import type { Step } from '../src/types.ts';
import { read, variants } from './keys.ts';

test('o passo incompleto aparece com o número que tem na tela', () => {
  assert.deepEqual(gaps([
    { type: 'goto', url: ' ' },
    { type: 'if', condition: { test: 'exists', selector: '#a' }, steps: [{ type: 'click', selector: '#b' }], otherwise: [{ type: 'runScript', scriptId: '' }] },
    { type: 'openTab', url: '' },
    { type: 'stop', error: false, message: '' },
    { type: 'extract', selector: '.preco', name: '', attribute: '', pattern: '', all: false },
    { type: 'click', selector: '', optional: true },
  ]), ['passo 1: falta o endereço', 'passo 2.2: falta o roteiro']);
});

test('chamar um roteiro apagado é um passo incompleto', () => {
  const steps: Step[] = [{ type: 'repeat', times: '2', steps: [{ type: 'runScript', scriptId: 'a' }] }];
  assert.deepEqual([gaps(steps, [{ id: 'a' }]), gaps(steps, [{ id: 'b' }])], [[], ['passo 1.1: falta o roteiro']]);
  assert.deepEqual([calls(steps, 'a'), calls(steps, 'b')], [true, false]);
});

test('os roteiros prontos chegam completos', () => {
  for (const t of TEMPLATES) assert.deepEqual(gaps(t.steps), [], t.name);
});

/** As variáveis que um roteiro pronto usa, fora as que ele mesmo cria. */
const used = (steps: Step[]) => [...JSON.stringify(steps).matchAll(/\{\{(\w+)/g)].map((m) => m[1]).filter((name) => !names(steps).includes(name));

test('em português, os roteiros prontos continuam com os nomes em português', () => {
  assert.deepEqual([...new Set(TEMPLATES.flatMap((t) => used(t.steps)))].sort(), ['aleatorio', 'chave2fa', 'data', 'elemento', 'email', 'hora', 'item', 'nome', 'perfil', 'senha', 'usuario']);
  assert.deepEqual([slot('aleatorio', ':1-100'), slot('url')], ['{{aleatorio:1-100}}', '{{url}}']);
});

for (const id of (Object.keys(LANGS) as Lang[]).filter((id) => id !== 'pt')) test(`os roteiros nascem com os nomes em inglês: ${id}`, async () => {
  setLang(id, JSON.parse(readFileSync(new URL(`../src/lang/${id}.json`, import.meta.url), 'utf8')));
  const { TEMPLATES: ready }: { TEMPLATES: typeof TEMPLATES } = await import(`../src/templates.ts?${id}`);
  for (const t of ready) assert.deepEqual(gaps(t.steps), [], t.name);
  assert.deepEqual([...new Set(ready.flatMap((t) => used(t.steps)))].sort(), ['date', 'element', 'email', 'item', 'key2fa', 'name', 'password', 'profile', 'random', 'time', 'username']);
  assert.deepEqual([...new Set(ready.flatMap((t) => names(t.steps)))].sort(), ['code', 'link', 'name', 'price', 'sites', 'status', 'summary', 'value']);
  const code = make('totp');
  assert.equal(code.type === 'totp' && code.name, 'code');
  assert.deepEqual([slot('aleatorio', ':1-100'), slot('url')], ['{{random:1-100}}', '{{url}}']);
  setLang('pt');
});

const KINDS = GROUPS.flatMap((g) => Object.keys(g.steps)) as Step['type'][];
const same = (a: Iterable<string>, b: Iterable<string>, why?: string) => assert.deepEqual([...a].sort(), [...b].sort(), why);
/** Os passos sem a identidade que a tela dá a eles. */
const plain = (steps: Step[]): Step[] => JSON.parse(JSON.stringify(steps, (key, value) => (key === 'uid' ? undefined : value)));
const click = (selector = 'a'): Step => ({ type: 'click', selector });
const repeat = (...steps: Step[]): Step => ({ type: 'repeat', times: '2', steps });
const either = (steps: Step[], otherwise: Step[] = []): Step => ({ type: 'if', condition: { test: 'exists', selector: '#a' }, steps, otherwise });

// Uma ação nova ou um campo com outro nome no núcleo não apareceria no editor, e o passo salvo não seria lido.
test('todo passo que o núcleo conhece tem lugar na tela, com os mesmos campos e a regra do que falta', () => {
  const model = read('crates/core/src/model.rs'), actions = variants(model, 'Action');
  assert.ok(Object.keys(actions).length > 20);
  same(KINDS, Object.keys(actions));
  // Fechar a aba atual não diz qual.
  for (const kind of KINDS) same(Object.keys(make(kind)).filter((k) => k !== 'type' && k !== 'uid').concat(kind === 'closeTab' ? ['target'] : []), actions[kind], kind);
  assert.deepEqual(variants(model, 'Condition'), { exists: ['selector'], missing: ['selector'], compare: ['left', 'op', 'right'] });
  same(Object.keys(COMPARE), Object.keys(variants(model, 'Compare')));

  const rust = read('crates/core/src/automation.rs'), press = rust.slice(rust.indexOf('async fn press('));
  same(KEYS, [...press.slice(0, press.indexOf('other =>')).matchAll(/"(\w+)" => \d+/g)].map((m) => m[1]));

  // O que falta em cada um logo que ele é posto; os que não estão aqui já podem rodar.
  const EMPTY = { goto: 'o endereço', waitFor: 'o seletor', switchTab: 'a aba', click: 'o seletor', type: 'o seletor', select: 'o seletor', hover: 'o seletor', upload: 'o seletor', extract: 'o seletor', saveRow: 'as colunas', setVar: 'o nome da variável', ask: 'o pedido', totp: 'a chave', if: 'o seletor', while: 'o seletor', forElements: 'o seletor', forItems: 'o nome da lista', runScript: 'o roteiro' };
  assert.deepEqual(Object.fromEntries(KINDS.map((k) => [k, missing(make(k), '1')?.replace(/^passo 1: faltam? /, '')]).filter(([, what]) => what)), EMPTY);

  // O núcleo recusaria o pedido só na hora de rodar, quando ninguém está olhando.
  const asks = (request: string) => missing({ ...make('ask'), request } as Step, '1');
  for (const slot of ['{{chave2fa}}', '{{ Key2FA }}', '{{cartão}}', '{{card}}', '{{cvv}}']) assert.equal(asks(`Use {{senha}} e ${slot}`), `passo 1: ${slot} não pode ir para a IA`);
  assert.equal(asks('Entre com {{usuario}} e {{senha}}'), null);

  // As variáveis com os dois nomes. As de cartão só o gravador escreve, e a tela não as oferece.
  setLang('en');
  const both = [...read('crates/core/src/vars.rs').split('const NAMES')[1].split('];')[0].matchAll(/\("(\w+)", "(\w+)"\)/g)];
  assert.ok(both.length > 20);
  assert.deepEqual(both.filter(([, pt, en]) => nameOf(pt) !== en).map((m) => m[1]), ['cartao', 'validade', 'mes_validade', 'ano_validade']);
  setLang('pt');
});

test('subir e descer um passo passa por todos os blocos e nunca o perde', () => {
  const shape = (steps: Step[]): string => steps.map((s) => (blocksOf(s).length ? `(${blocksOf(s).map((b) => shape(inside(s, b))).join('|')})` : 'selector' in s && s.selector)).join(' ');
  const ids = (steps: Step[]): number[] => steps.flatMap((s) => [s.uid!, ...blocksOf(s).flatMap((b) => ids(inside(s, b)))]);
  const start = withIds([click('a'), either([click('b')], [click('c')]), repeat(click('d')), click('x')]), x = start[3].uid!, all = ids(start).sort();
  const walk = (from: Step[], dir: -1 | 1) => {
    const seen = [from];
    for (let next: Step[] | null; (next = move(seen.at(-1)!, x, dir)); seen.push(next)) assert.ok(seen.length < 20, 'não para');
    return seen;
  };
  const up = walk(start, -1), shapes = ['a (b|c) (d) x', 'a (b|c) (d x)', 'a (b|c) (x d)', 'a (b|c) x (d)', 'a (b|c x) (d)', 'a (b|x c) (d)', 'a (b x|c) (d)', 'a (x b|c) (d)', 'a x (b|c) (d)', 'x a (b|c) (d)'];
  assert.deepEqual(up.map(shape), shapes, 'a lista que entrou não muda');
  assert.deepEqual(walk(up.at(-1)!, 1).map(shape), shapes.toReversed());
  for (const steps of up) assert.deepEqual(ids(steps).sort(), all, shape(steps));
});

test('trocar o tipo de um passo nunca some com os passos de dentro', () => {
  const blocks = ['if', 'repeat', 'while', 'forElements', 'forItems'];
  for (const [s, wanted] of [[either([click()], [click(), click()]), ['if']], [either([], [click()]), ['if']], [either([click()]), blocks], [repeat(click(), repeat(click())), blocks], [either([]), KINDS]] as const) {
    const [step] = withIds([{ ...s, optional: true }]);
    same(KINDS.filter((k) => canBecome(step, k)), wanted);
    for (const kind of KINDS.filter((k) => canBecome(step, k))) {
      const next = become(step, kind);
      assert.deepEqual([next.type, next.uid, next.optional, count([next])], [kind, step.uid, true, count([step])]);
      for (const b of blocksOf(step)) if (inside(step, b).length) assert.deepEqual(inside(next, b), inside(step, b), `${step.type} → ${kind}`);
    }
  }
});

// A identidade já se chamou `key`, o nome do campo da tecla: o passo de apertar uma tecla a perdia.
test('dar identidade aos passos não muda nada do que eles dizem', () => {
  const one = plain(KINDS.map(make)), steps = [...one, either(one, [repeat(...one)])], before = structuredClone(steps), ready = withIds(steps);
  assert.deepEqual(plain(ready), before);
  assert.deepEqual(steps, before);
  const ids: number[] = [];
  JSON.stringify(ready, (key, value) => { if (key === 'uid') ids.push(value); return value; });
  assert.deepEqual([ids.length, new Set(ids).size], [count(steps), count(steps)]);
  const press = make('press');
  assert.equal(press.type === 'press' && press.key, 'Enter');
});

// Pôr pausas esquecia o intervalo entre uma volta e a seguinte, e pôr de novo as duplicava.
test('a pausa entre os passos vale também entre as voltas e não repete na segunda vez', () => {
  /** `.` é uma pausa. */
  const shape = (steps: Step[]): string => steps.map((s) => (blocksOf(s).length ? `(${blocksOf(s).map((b) => shape(inside(s, b))).join('|')})` : s.type === 'wait' ? '.' : s.type[0])).join('');
  const wait = pause(5, 9), cases: [Step[], string][] = [
    [[click(), click()], 'c.c'], [[repeat(click(), click())], '(c.c.)'], [[either([click(), click()], [click()])], '(c.c|c)'], [[click(), repeat(either([click()]), click())], 'c.((c|).c.)'],
    [[repeat(click(), { type: 'break' })], '(c.b)'], [[repeat(click(), { type: 'continue' })], '(c.c)'], [[repeat(click(), { type: 'stop', error: false, message: '' })], '(c.s)'],
    [[repeat(wait, click())], '(.c)'], [[repeat(click(), wait)], '(c.)'], [[repeat()], '()'], [[click(), wait, click()], 'c.c'],
    ...(['while', 'forElements', 'forItems'] as const).map((kind): [Step[], string] => [[{ ...make(kind), steps: [click()] } as Step], '(c.)']),
  ];
  for (const [steps, wanted] of cases) {
    const once = paced(steps, 1000, 2000);
    assert.equal(shape(once), wanted);
    assert.equal(loose(steps), pauses(once) - pauses(steps), `o que a tela diz que vai pôr em ${wanted}`);
    assert.equal(loose(once), 0);
    assert.deepEqual(paced(once, 1, 1), once, 'a segunda vez não muda nada');
    const times = JSON.stringify(retimed(once, 3, 4)).match(/"minMs":\d+,"maxMs":\d+/g) ?? [];
    assert.deepEqual(times, Array(pauses(once)).fill('"minMs":3,"maxMs":4'), 'as de dentro dos blocos também mudam');
  }
  const newest = pause(700, 900);
  assert.deepEqual([pauseTime([click()]), pauseTime([repeat(newest), wait])], [[1000, 3000], [700, 900]]);
});

test('um perfil que ainda abre não mostra um passo sem número', () => {
  const say = (status: Parameters<typeof standing>[0]['status'], step = '', rows = 0) => standing({ status, step, row: 2, rows });
  assert.deepEqual([say('running'), say('running', '', 9), say('running', '2.1'), say('running', '2.1', 1), say('running', '2.1', 9)], ['abrindo…', 'abrindo…', 'passo 2.1', 'passo 2.1', 'linha 2 de 9, passo 2.1']);
  assert.deepEqual((['waiting', 'done', 'error', 'cancelled', 'skipped'] as const).map((x) => say(x, '2.1')), ['na fila', 'concluído', 'falhou', 'cancelado', 'sem linha na planilha']);
});

test('o seletor pelo texto usa a palavra da língua do app', () => {
  const words = /\^\((\w+(?:\|\w+)*)\)=/.exec(read('crates/core/src/automation.js'))![1].split('|');
  for (const id of Object.keys(LANGS) as Lang[]) {
    setLang(id);
    assert.equal(byText('x'), id === 'pt' ? 'texto=x' : 'text=x', id);
    assert.ok(words.includes(byText('x').split('=')[0]), `o núcleo não lê ${byText('x')}`);
  }
  setLang('pt');
});
