import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { capital, clock, LANGS, list, plural, setLang, split, t, week, type Lang, type Words } from '../src/lang.ts';
import { nameOf } from '../src/steps.ts';
import { keysOf, sources } from './keys.ts';

const wanted = new Set<string>();

test('todo texto traduzível está escrito onde é usado', () => {
  for (const { file, code } of sources()) {
    const { keys, bad } = keysOf(code);
    assert.deepEqual(bad, [], file);
    keys.forEach((k) => wanted.add(k));
  }
  assert.ok(wanted.size > 1000);
});

/** Os `{valores}` e as marcas de uma frase. `{{variável}}` é um exemplo, que pode ser traduzido. */
const parts = (text: string) => [...new Set(text.replace(/\{\{[^{}]*\}\}/g, '').match(/\{\w+\}/g)), ...(text.match(/<\/?\w+>/g) ?? [])].sort();

for (const [id, [, locale]] of Object.entries(LANGS).filter(([id]) => id !== 'pt')) {
  test(`as telas estão inteiras em ${locale}`, () => {
    const words: Words = JSON.parse(readFileSync(new URL(`../src/lang/${id}.json`, import.meta.url), 'utf8'));
    assert.deepEqual([...wanted].filter((k) => !words[k]), [], 'faltam');
    assert.deepEqual(Object.keys(words).filter((k) => !wanted.has(k)), [], 'sobram');
    setLang(id as Lang);
    // O espanhol e o francês têm uma forma só para milhões, que aqui é igual à comum.
    const forms = new Intl.PluralRules(locale).resolvedOptions().pluralCategories.filter((f) => id === 'ru' || f !== 'many').sort();
    for (const [key, entry] of Object.entries(words)) {
      const [, many] = /^[^|]+\|([^|]+)$/s.exec(key) ?? [], source = many ?? key;
      assert.equal(typeof entry, many ? 'object' : 'string', key);
      if (typeof entry !== 'string') assert.deepEqual(Object.keys(entry).sort(), forms, key);
      for (const said of typeof entry === 'string' ? [entry] : Object.values(entry)) {
        assert.ok(said.trim(), key);
        if (id !== 'es' && /[à-ü]/i.test(source)) assert.notEqual(said, source, 'ficou em português');
        for (const [, name] of said.matchAll(/\{\{(\w+)/g)) assert.equal(name, nameOf(name), `${key}: a variável tem de estar em inglês`);
        // Sem `{n}` no original, o número vem antes; a tradução pode pô-lo em outro lugar.
        const free = many && !source.includes('{n}');
        assert.deepEqual(parts(said).filter((x) => !free || x !== '{n}'), parts(source), `${key} → ${said}`);
        assert.equal(/^\s/.test(said) || /\s$/.test(said), /^\s/.test(source) || /\s$/.test(source), `${key} → ${said}`);
      }
    }
    setLang('pt');
  });
}

test('a contagem usa a forma que a língua pede', () => {
  setLang('ru', { 'perfil|perfis': { one: 'профиль', few: 'профиля', many: 'профилей', other: 'профиля' }, 'Abrir {name}': 'Открыть {name}' });
  assert.deepEqual([1, 3, 5, 21].map((n) => plural(n, 'perfil', 'perfis')), ['1 профиль', '3 профиля', '5 профилей', '21 профиль']);
  assert.equal(t('Abrir {name}', { name: '{x}' }), 'Открыть {x}');
  assert.equal(t('Sem tradução'), 'Sem tradução');
  setLang('pt');
  assert.deepEqual([plural(1, 'perfil', 'perfis'), plural(2, 'Apagar {n} perfil?', 'Apagar {n} perfis?')], ['1 perfil', 'Apagar 2 perfis?']);
});

test('o que só separa dois sentidos da mesma frase não aparece', () => {
  assert.deepEqual([t('Status##vários'), t('#nome')], ['Status', '#nome']);
  setLang('en', { 'Status##vários': 'Statuses', 'Status': 'Status' });
  assert.deepEqual([t('Status##vários'), t('Status'), t('Próxima##link do site')], ['Statuses', 'Status', 'Próxima']);
  setLang('pt');
});

test('uma lista digitada aceita a vírgula do chinês, e a mostrada usa a separação da língua', () => {
  assert.deepEqual(split(' br, principal,, 主号，工作、a；b c '), ['br', 'principal', '主号', '工作', 'a', 'b c']);
  assert.equal(list(['a', 'b']), 'a, b');
  setLang('zh');
  assert.equal(list(['a', 'b']), 'a、b');
  setLang('pt');
});

test('a semana e a hora seguem a língua', () => {
  assert.deepEqual([week()[0], clock('21:00'), clock('09:05')], [0, '21:00', '09:05']);
  setLang('en');
  assert.equal(week()[0], 0);
  assert.match(clock('21:00'), /^9:00\sPM$/);
  for (const id of ['es', 'fr', 'de', 'ru', 'zh'] as const) {
    setLang(id);
    assert.deepEqual([week(), clock('21:00')], [[1, 2, 3, 4, 5, 6, 0], '21:00'], id);
  }
  setLang('pt');
});

test('o erro que vira aviso começa com maiúscula', () => {
  assert.deepEqual(['é preciso escolher', 'файл не найден', '3 perfis', ''].map(capital), ['É preciso escolher', 'Файл не найден', '3 perfis', '']);
});
