import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { LANGS, setLang, type Lang } from '../src/lang.ts';
import { calls, gaps, make, names, slot } from '../src/steps.ts';
import { TEMPLATES } from '../src/templates.ts';
import type { Step } from '../src/types.ts';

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
  assert.deepEqual([...new Set(ready.flatMap((t) => names(t.steps)))].sort(), ['code', 'link', 'name', 'price', 'sites', 'status', 'value']);
  const code = make('totp');
  assert.equal(code.type === 'totp' && code.name, 'code');
  assert.deepEqual([slot('aleatorio', ':1-100'), slot('url')], ['{{random:1-100}}', '{{url}}']);
  setLang('pt');
});
