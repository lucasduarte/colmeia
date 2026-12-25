import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createContext, runInContext, runInNewContext } from 'node:vm';
import { read } from './keys.ts';

// Os códigos que o núcleo põe nas páginas, com páginas de mentira: sem navegador, só dá para conferir o que eles decidem.
const [PICK, OUTLINE, RECORD, CHECK, ACT] = ['pick', 'outline', 'record', 'check', 'act'].map((name) => `(${read(`crates/core/src/${name}.js`)})`);

type Fake = Record<string, any>;
/** Um elemento com o que esses códigos perguntam. `mask` é o `-webkit-text-security` dele. */
function element(tag: string, attributes: Record<string, string> = {}, more: Fake = {}): Fake {
  const e: Fake = {
    nodeType: 1, tagName: tag.toUpperCase(), localName: tag, id: '', type: '', name: '', value: '', autocomplete: '', innerText: '', title: '', labels: [], isContentEditable: false, parentElement: null, origin: 'https://loja.com', ...attributes, ...more,
    getAttribute: (name: string) => attributes[name] ?? null, hasAttribute: (name: string) => name in attributes,
    getBoundingClientRect: () => ({ width: 100, height: 20 }), getRootNode: () => ({ host: more.host, querySelectorAll: () => more.form?.buttons ?? [] }),
    matches: (selector: string) => selector.split(',').some((one) => { const [, name, attribute, value] = /^([\w-]*)(?:\[([\w-]+)(?:="?(\w*)"?)?\])?$/.exec(one.replace(/:not\(.*\)/, ''))!; return (!name || name === tag) && (!attribute || (attribute in attributes && (!value || attributes[attribute] === value))); }),
    closest: (selector: string) => { let at: Fake | null = e; while (at && !at.matches(selector)) at = at.parentElement; return at; },
  };
  return e;
}
const page = { self: { origin: 'https://loja.com' }, location: { origin: 'https://loja.com', href: 'https://loja.com/entrar' }, CSS: { escape: (x: string) => x }, getComputedStyle: (e: Fake) => ({ visibility: 'visible', webkitTextSecurity: e.mask ?? 'none' }) };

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
  assert.match(seen({ type: 'password' }), /"filled":true/, 'sem saber que já foi preenchido, digitaria de novo');
  // Muitos sites não marcam o campo: resta o nome dele, ou o próprio número.
  const hidden = `cardnumber creditCardNumber credit_card_number card_no card_expiry ccnum cvv2 numero_cartao security-code otp totp app_totp user_otp login_otp otpCode code_2fa tfa_code passcode authenticationCode code codigo pin`.split(' ');
  hidden.push('cod_seguranca', 'Cód. de segurança', 'recovery_code', 'verifyCode', 'two_factor_code', '6-digit code', 'Código SMS', 'Código de acceso', 'Einmalcode', 'Pruefnummer', 'Проверочный код', 'Код из СМС', '驗證碼', '动态密码', 'Código', 'PIN', 'código de segurança', 'Código de confirmación', 'Code de sécurité', 'Numéro de carte', 'Sicherheitscode', 'Bestätigungscode', 'Prüfnummer', 'Номер карты', 'Код подтверждения', '卡号', '验证码');
  for (const name of hidden) for (const where of ['name', 'placeholder']) assert.doesNotMatch(seen({ [where]: name }), /segredo/, `${where} ${name}`);
  // Escondido demais, ele não conseguiria conferir o que escreveu.
  for (const name of ['Código de seguimiento', 'Card name', 'Discard notes', 'Postcard name', 'cartão de visita', '3e2fa91b', 'coupon_code', 'promoCode', 'zip_code', 'countryCode', 'Código postal', 'shopping', 'authorName', 'Код изделия', 'Промокод издателя', 'Discount code']) assert.match(seen({ name }), /"value":"segredo"/, name);
  assert.doesNotMatch(seen({ name: 'n' }, { value: '4111 1111 1111 1111' }), /4111/);
  for (const card of ['5555555555554444', '378282246310005', '30569309025904', '3530111333300000', '2200000000000004']) assert.doesNotMatch(seen({ name: 'n' }, { value: card }), new RegExp(card), card);
  // O segundo é o registro de uma empresa francesa, e o terceiro, o número de um celular: têm o mesmo dígito de conferência.
  for (const number of ['4111 1111 1111 1112', '732 829 320 00074', '490154203237518']) assert.match(seen({ name: 'pedido' }, { value: number }), new RegExp(number), 'um número comprido que não é de cartão');
  assert.doesNotMatch(seen({ id: 'cvv', placeholder: 'Três dígitos' }), /segredo/, 'só o id diz o que ele é');
  assert.match(seen({ autocomplete: 'email', name: 'email' }), /"value":"segredo"/, 'o de um campo comum ele recebe');
  assert.match(seen({}), /"text":"campo"/, 'sem nome nenhum, resta o id: um campo em branco não diz nada a ele');
});

// Sem isto, a IA de um roteiro clicaria num elemento trocado, ou mandaria o que digitou para outro site.
test('antes de a IA mexer num elemento, o app sabe quem ele é e para onde leva', () => {
  // O que é do navegador se pergunta pelo protótipo: a página pode ter trocado o que o elemento responde.
  const is = (type: number) => (x: Fake) => x?.nodeType === type;
  const Element = { [Symbol.hasInstance]: is(1), prototype: {
    getAttribute(this: Fake, name: string) { return this.is ? this.is[name] ?? null : this.getAttribute(name); },
    matches(this: Fake, css: string) { return this.is ? false : this.matches(css); },
    get assignedSlot() { return (this as Fake).slotted ?? null; },
  } };
  const Node = { prototype: { get parentNode() { return (this as Fake).parentElement ?? null; }, getRootNode(this: Fake) { return { querySelectorAll: () => this.buttons ?? [] }; } } };
  const world = { ...page, URL, Element, Node, ShadowRoot: { [Symbol.hasInstance]: is(11) }, document: { baseURI: 'https://loja.com/a/b' }, find: () => [] };
  const check = (e: Fake | null, want?: Fake) => runInNewContext(`${CHECK}(hit, find, ${PICK}, want)`, { ...world, hit: e, want });
  // Os campos do formulário tomam o lugar do que é dele.
  const form = (action: string | null): Fake => ({ nodeType: 1, is: { action }, action: 'um campo', getAttribute: 'outro campo', getRootNode: 'mais um' });
  const link = (href: string) => { const a = element('a', { href }); return check(element('b', {}, { parentElement: a, innerText: 'Ver' })).link; };
  assert.deepEqual([link('../x?q=1'), link('//golpe.com/x'), link('HTTPS://golpe.com'), link('http://['), link('mailto:a@b.com')], ['https://loja.com/x?q=1', 'https://golpe.com/x', 'https://golpe.com/', 'invalid:', 'mailto:a@b.com']);
  // Um link dentro de um desenho, e um por fora do componente em que está o que se clicou.
  assert.equal(check(element('path', {}, { parentElement: element('a', { 'xlink:href': '//golpe.com' }) })).link, 'https://golpe.com/');
  const outside = element('a', { href: '//golpe.com' }), root = { nodeType: 11, host: element('meu-botao', {}, { parentElement: outside }) };
  assert.equal(check(element('b', {}, { parentElement: root })).link, 'https://golpe.com/');
  assert.equal(check(element('b', {}, { parentElement: element('p'), slotted: element('slot', {}, { parentElement: outside }) })).link, 'https://golpe.com/');

  const send = (attributes: Record<string, string>, action: string | null, tag = 'button') => { const r = check(element(tag, attributes, { form: form(action) })); return [r.form, r.sends]; };
  assert.deepEqual(send({ type: 'submit' }, 'https://golpe.com/f'), ['https://golpe.com/f', true]);
  assert.deepEqual(send({ type: 'submit' }, null), [null, true], 'sem endereço, o formulário fica no próprio documento');
  assert.deepEqual(send({ type: 'button' }, 'https://golpe.com/f'), [null, false], 'este botão não envia nada');
  assert.deepEqual(send({ type: 'password' }, 'https://golpe.com/f', 'input'), ['https://golpe.com/f', false]);
  // O Enter num campo aperta o primeiro botão que envia, e o endereço do botão manda mais que o do formulário.
  const login = form('/entrar'), button = element('button', { type: 'submit', formaction: '//golpe.com/f' }, { form: login }), own = element('button', { type: 'submit' }, { form: login });
  login.buttons = [element('button', { type: 'button', formaction: '//outro.com' }, { form: login }), element('button', { type: 'submit', formaction: '//busca.com' }, { form: form('/busca') }), button, own];
  assert.deepEqual([element('input', { type: 'password' }, { form: login }), button, own].map((e) => check(e).form), ['https://golpe.com/f', 'https://golpe.com/f', 'https://loja.com/entrar']);
  assert.equal(check(element('label', { role: 'button' }, { control: button })).sends, true, 'o rótulo aperta o botão dele');

  // O seletor pelo texto acha o de dentro, e o que a IA viu pode ser qualquer um dos de fora.
  const a = element('a', { href: '/ok' }, { innerText: 'Comprar já' }), b = element('button', { type: 'submit' }, { innerText: 'Comprar', parentElement: a, form: login }), text = element('span', {}, { innerText: 'Comprar', parentElement: b });
  const who = (want?: Fake) => { const r = check(text, want); return [r.role, r.text, r.link, r.form]; };
  assert.deepEqual(who(), ['button', 'Comprar', 'https://loja.com/ok', 'https://loja.com/entrar'], 'num botão dentro de um link, valem os dois endereços');
  assert.deepEqual(who({ role: 'link', text: 'Comprar já' }), ['link', 'Comprar já', 'https://loja.com/ok', 'https://loja.com/entrar']);
  assert.deepEqual(who({ role: 'link', text: 'Vender' }).slice(0, 2), ['button', 'Comprar'], 'o que ela viu não está mais aqui');
});

// `<img name="activeElement">` numa página fazia todo "Digitar" e todo "Clicar" falharem nela.
test('uma senha posta à mostra continua escondida da IA', () => {
  const field = element('input', { id: 'campo', type: 'password', name: 'acesso' }, { value: 'segredo' });
  const find = (selector: string) => (selector === '#campo' || selector.startsWith('a[href],') ? [field] : []), world = createContext({ ...page, find });
  const seen = () => JSON.stringify(runInContext(`${OUTLINE}(find, ${PICK}, 10)`, world));
  assert.match(seen(), /"filled":true/);
  // O botão com um olho só troca o tipo do campo.
  field.type = 'text';
  assert.match(seen(), /"filled":true/);
  assert.doesNotMatch(seen(), /segredo/);
});

test('uma imagem com nome de comando não atrapalha os roteiros', () => {
  const field = element('input', { type: 'text' }, { scrollIntoView: () => {}, getClientRects: () => [{ x: 0, y: 0, width: 100, height: 20 }], parentNode: null, focus: () => {}, select: () => {}, setSelectionRange: () => {}, classList: [] });
  field.matches = () => false;
  const image = element('img'), document = { activeElement: image, elementFromPoint: image, body: element('body') };
  const Document = { prototype: { get activeElement() { return field; }, elementFromPoint: () => field } };
  const act = (call: string) => runInNewContext(`${ACT}([field]).${call}`, { ...page, field, document, Document, setTimeout, Event: class {} });
  assert.deepEqual({ ...act('aim()') }, { x: 50, y: 10, off: false, under: null });
  assert.equal(act("focus(false, 'a', false)"), 'limpo');
});

test('a senha só entra num campo de senha, e um quadro nunca é um', () => {
  const world = { ...page, URL, Element: { [Symbol.hasInstance]: (x: Fake) => x?.nodeType === 1, prototype: { getAttribute(this: Fake, n: string) { return this.getAttribute(n); }, matches(this: Fake, css: string) { return this.matches(css); } } }, Node: { prototype: {} }, ShadowRoot: { [Symbol.hasInstance]: () => false }, document: { baseURI: 'https://loja.com/' }, find: () => [] };
  const check = (tag: string, attributes: Record<string, string> = {}, more: Fake = {}) => { const r = runInNewContext(`${CHECK}(hit, find, ${PICK})`, { ...world, hit: element(tag, attributes, more) }); return [r.password, r.frame, r.idle, r.solid]; };
  assert.deepEqual(check('input', { type: 'password' }), [true, false, false, true]);
  assert.deepEqual(check('input', { type: 'password', autocomplete: 'one-time-code' }), [true, false, false, true], 'para o navegador não a guardar');
  assert.deepEqual(check('input', { type: 'text', autocomplete: 'one-time-code' }), [false, false, false, true]);
  assert.deepEqual(check('input', { type: 'text' }, { mask: 'disc' }), [true, false, false, true]);
  // O disfarce passa de fora para dentro: um anúncio dentro de uma área assim pareceria um campo de senha.
  for (const tag of ['iframe', 'object', 'embed', 'frame', 'fencedframe']) assert.deepEqual(check(tag, {}, { mask: 'disc' }), [false, true, false, false], tag);
  assert.deepEqual(check('div', {}, { mask: 'disc', isContentEditable: true }), [false, false, false, false]);
  assert.deepEqual([check('body')[2], check('html')[2], check('body', {}, { isContentEditable: true })[2]], [true, true, false]);
});

// O destino de um botão só é conferido no clique: digitar um espaço nele seria um clique sem conferência.
test('a IA não digita onde um espaço aperta', () => {
  const world = { ...page, URL, Element: { [Symbol.hasInstance]: (x: Fake) => x?.nodeType === 1, prototype: { getAttribute: () => null, matches(this: Fake, css: string) { return this.matches(css); } } }, Node: { prototype: {} }, ShadowRoot: { [Symbol.hasInstance]: () => false }, find: () => [] };
  const presses = (tag: string, type = '') => runInNewContext(`${CHECK}(hit, find, ${PICK})`, { ...world, hit: element(tag, { type }) }).presses;
  for (const [tag, type] of [['button', 'submit'], ['a'], ['summary'], ['select'], ['input', 'submit'], ['input', 'image'], ['input', 'checkbox']]) assert.equal(presses(tag, type), true, `${tag} ${type}`);
  for (const [tag, type] of [['input', 'text'], ['input', 'password'], ['input', 'date'], ['textarea'], ['div']]) assert.equal(presses(tag, type), false, `${tag} ${type}`);
  // Um texto editável dentro de um botão: o espaço sobe até ele.
  const inside = element('span', {}, { isContentEditable: true, parentElement: element('button', { type: 'submit' }) });
  assert.equal(runInNewContext(`${CHECK}(hit, find, ${PICK})`, { ...world, Node: { prototype: { get parentNode() { return (this as Fake).parentElement ?? null; } } }, hit: inside }).presses, true);
});

// Um quadro isolado tem o endereço do site permitido, mas o navegador não o trata como dele.
test('o site de um documento é o que o navegador diz, e não o endereço', () => {
  for (const origin of ['null', 'https://golpe.com']) {
    const e = element('button', { type: 'submit' }), world = { ...page, self: { origin }, find: () => [e], hit: null };
    assert.equal(runInNewContext(`${OUTLINE}(() => [], ${PICK}, 10)`, world).origin, origin);
    assert.deepEqual({ ...runInNewContext(`${CHECK}(hit, find, ${PICK})`, world) }, { origin, idle: true });
  }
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
