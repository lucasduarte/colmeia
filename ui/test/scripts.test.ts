import assert from 'node:assert/strict';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { read } from './keys.ts';

// Os códigos que o núcleo põe nas páginas, com páginas de mentira: sem navegador, só dá para conferir o que eles decidem.
const [PICK, OUTLINE, RECORD] = ['pick', 'outline', 'record'].map((name) => `(${read(`crates/core/src/${name}.js`)})`);

type Fake = Record<string, any>;
/** Um elemento com o que esses códigos perguntam. `mask` é o `-webkit-text-security` dele. */
function element(tag: string, attributes: Record<string, string> = {}, more: Fake = {}): Fake {
  const e: Fake = {
    nodeType: 1, tagName: tag.toUpperCase(), id: '', type: '', name: '', value: '', autocomplete: '', innerText: '', title: '', labels: [], isContentEditable: false, parentElement: null, origin: 'https://loja.com', ...attributes, ...more,
    getAttribute: (name: string) => attributes[name] ?? null, hasAttribute: (name: string) => name in attributes,
    getBoundingClientRect: () => ({ width: 100, height: 20 }), getRootNode: () => ({ host: more.host }),
    matches: (selector: string) => selector.split(',').some((one) => { const [, name, attribute, value] = /^([\w-]*)(?:\[([\w-]+)(?:=(\w+))?\])?$/.exec(one)!; return (!name || name === tag) && (!attribute || (attribute in attributes && (!value || attributes[attribute] === value))); }),
    closest: (selector: string) => { let at: Fake | null = e; while (at && !at.matches(selector)) at = at.parentElement; return at; },
  };
  return e;
}
const page = { CSS: { escape: (x: string) => x }, getComputedStyle: (e: Fake) => ({ visibility: 'visible', webkitTextSecurity: e.mask ?? 'none' }) };

test('o assistente não recebe o que está escrito em campos de senha, cartão e código', () => {
  const seen = (attributes: Record<string, string>, more: Fake = {}) => {
    const e = element('input', { id: 'campo', type: 'text', ...attributes }, { value: 'segredo', ...more });
    const find = (selector: string) => (selector === '#campo' || selector.startsWith('a[href],') ? [e] : []);
    return JSON.stringify(runInNewContext(`${OUTLINE}(find, ${PICK}, 10)`, { ...page, find }));
  };
  for (const [attributes, more] of [
    [{ type: 'password' }], [{ autocomplete: 'current-password' }], [{ autocomplete: 'new-password' }], [{ autocomplete: 'one-time-code' }], [{ autocomplete: 'cc-number' }], [{ autocomplete: 'billing cc-csc' }],
    [{ autocomplete: 'cc-exp' }], [{ autocomplete: 'cc-exp-month' }], [{ autocomplete: 'CC-EXP-YEAR' }], [{ name: 'pin' }, { mask: 'disc' }],
  ] as [Record<string, string>, Fake?][]) {
    const said = seen(attributes, more);
    assert.doesNotMatch(said, /segredo/, JSON.stringify(attributes));
    assert.match(said, /"selector":"#campo"/, 'ele ainda precisa saber que o campo existe');
  }
  assert.match(seen({ autocomplete: 'email', name: 'email' }), /"value":"segredo"/, 'o de um campo comum ele recebe');
});

/** O que o gravador avisa quando estes eventos chegam a uma página em https://loja.com. */
function recorded(...events: [type: string, on: Fake, more?: Fake][]) {
  const heard: Record<string, ((e: Fake) => void)[]> = {}, sent: Fake[] = [], all = new Set<Fake>();
  for (let [, e] of events) for (; e; e = e.parentElement ?? e.host) all.add(e);
  const window: Fake = {
    ...page, location: { origin: 'https://loja.com' }, document: { readyState: 'complete', querySelectorAll: () => [], addEventListener: () => {}, documentElement: { clientWidth: 1000 } }, scrollY: 0, setTimeout: () => 0, clearTimeout: () => {},
    addEventListener: (type: string, fn: (e: Fake) => void) => { (heard[type] ??= []).push(fn); }, colmeiaRec: (text: string) => sent.push(JSON.parse(text)), find: (selector: string) => [...all].filter((e) => selector === `#${e.id}`),
  };
  window.window = window.top = window;
  runInNewContext(`${RECORD}(find, ${PICK})`, window);
  for (const [type, on, more] of events) for (const fn of heard[type] ?? []) fn({ type, isTrusted: true, button: type === 'auxclick' ? 1 : 0, detail: 1, clientX: 0, target: on, composedPath: () => [on], ...more });
  return sent.map((x) => (x.t === 'click' ? `click ${x.s}` : x.t));
}

// Um link que abria outra aba passava por um clique comum, e o roteiro terminava com uma aba a mais ou a menos.
test('o gravador sabe quais links abrem outra aba', () => {
  const link = (tag = 'a', more: Record<string, string> = {}, extra: Fake = {}) => element(tag, { id: 'ir', href: '/x', ...more }, extra);
  for (const tag of ['a', 'area']) {
    for (const key of ['ctrlKey', 'shiftKey', 'metaKey']) assert.deepEqual(recorded(['click', link(tag), { [key]: true }]), ['link'], `${tag} com ${key}`);
    assert.deepEqual(recorded(['auxclick', link(tag)]), ['link'], `${tag} com o botão do meio`);
  }
  assert.deepEqual(recorded(['click', element('b', {}, { parentElement: link() }), { ctrlKey: true }]), ['link'], 'o clique cai no que está dentro do link');
  assert.deepEqual(recorded(['auxclick', element('b', {}, { host: link() })]), ['link'], 'o link em volta de um componente');

  assert.deepEqual(recorded(['click', link()]), ['click #ir']);
  assert.deepEqual(recorded(['click', link('a', { target: '_blank' })]), ['click #ir'], 'esta aba quem abre é a página, e o clique basta');
  // O navegador baixa ali mesmo o arquivo do próprio site; o de outro site ele abre em outra aba.
  assert.deepEqual(recorded(['click', link('a', { download: '' }), { ctrlKey: true }]), ['click #ir']);
  assert.deepEqual(recorded(['click', link('a', { download: '' }, { origin: 'https://outro.com' }), { ctrlKey: true }]), ['link']);
  assert.deepEqual(recorded(['auxclick', link('a', { download: '' })], ['auxclick', element('button', { id: 'ok' })], ['auxclick', link(), { button: 2 }]), []);
  assert.deepEqual(recorded(['click', element('button', { id: 'ok' }), { ctrlKey: true }]), ['click #ok']);
  assert.deepEqual(recorded(['click', element('a', { id: 'ir' }), { ctrlKey: true }]), ['click #ir'], 'sem endereço, não é um link');
  assert.deepEqual(recorded(['click', link(), { ctrlKey: true, isTrusted: false }]), [], 'o que a página faz sozinha não vira passo');
});
