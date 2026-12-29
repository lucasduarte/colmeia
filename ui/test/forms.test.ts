import assert from 'node:assert/strict';
import { beforeEach, test } from 'node:test';
import { engineFor } from '../src/engine.ts';
import { hasExtension } from '../src/extension.ts';
import { LANGS, setLang, type Lang } from '../src/lang.ts';
import { kept, nudge, read as readNumber, readDegrees, shown, typed, type Limits } from '../src/number.ts';
import { backupText, few, FINGERPRINT, firstToRecord, isDue, marked, NO_FILTER, ownSignature, recordable, toCreate, unfinished, visible } from '../src/profiles.ts';
import { removable } from '../src/proxies.ts';
import type { Data, Extension, Fingerprint, NewIdentity, Profile, Reminder, When } from '../src/types.ts';
import { describe, staysOn, turned } from '../src/when.ts';
import { zoneExists, zoneLost, zoneName } from '../src/zone.ts';
import { read, variants } from './keys.ts';

beforeEach(() => setLang('pt'));

const profile = (id: string, more: Partial<Profile> = {}) => ({ id, name: id, notes: '', tags: [], groupId: null, statusId: null, favorite: false, deletedAt: null, account: { username: '', password: '', totp: '' }, ...more }) as unknown as Profile;

test('as ações em massa só alcançam os perfis marcados que o filtro está mostrando', () => {
  const all = [profile('1', { name: 'João', groupId: 'g' }), profile('2', { name: 'Bia', tags: ['Loja'] }), profile('3', { name: 'Caio', deletedAt: '2026-01-01' }), profile('4', { name: 'Davi', account: { username: 'joana@x.com', password: '', totp: '' } })];
  const picked = new Set(['4', '2', '1', '3', 'apagado']), reached = (filter = {}, trash = false) => marked(visible(all, { ...NO_FILTER, ...filter }, trash), picked);
  assert.deepEqual(reached(), ['1', '2', '4'], 'na ordem da lista, sem os da lixeira e sem quem não existe mais');
  assert.deepEqual(reached({ query: ' joao ' }), ['1'], 'a busca não liga para acento nem maiúscula');
  assert.deepEqual([reached({ query: 'JOA' }), reached({ query: 'loja' }), reached({ tag: 'Loja' }), reached({ group: 'g' }), reached({ group: '-' }), reached({ favorite: true })], [['1', '4'], ['2'], ['2'], ['1'], ['2', '4'], []]);
  assert.deepEqual(reached({}, true), ['3']);
});

// A coluna "Usado por" não conta os da lixeira: sem dizer isso, um proxy que ela mostra livre parecia ficar sem motivo.
test('dos proxies marcados, só os que nenhum perfil usa são apagados', () => {
  const proxies = ['a', 'b', 'c', 'd'].map((id) => ({ id, name: id })), use = (id: string, proxyId: string | null, deletedAt: string | null = null) => profile(id, { proxyId, deletedAt });
  const split = (profiles: Profile[]) => { const { free, used } = removable(proxies, profiles); return [free.map((p) => p.id), used.map((x) => [x.proxy.id, ...x.users])]; };
  assert.deepEqual(split([use('Ana', 'b'), use('Bia', 'c', '2026-01-01'), use('Caio', 'b'), use('Davi', null), use('Eva', 'outro')]), [['a', 'd'], [['b', 'Ana', 'Caio'], ['c', 'Bia (na lixeira)']]]);
  assert.deepEqual([split([]), split(proxies.map((p) => use(p.name, p.id)))[0]], [[['a', 'b', 'c', 'd'], []], []]);
  assert.deepEqual([5, 6, 8].map((n) => few(Array.from({ length: n }, (_, i) => `${i}`))), ['0, 1, 2, 3, 4', '0, 1, 2, 3, 4 e mais 1', '0, 1, 2, 3, 4 e mais 3']);
});

test('o perfil novo leva só o que foi escolhido na janela', () => {
  const place = { timezoneSource: 'custom', timezone: 'America/Sao_Paulo', languageSource: 'system', languages: ['pt-BR'], geoSource: 'custom', latitude: -23.5, longitude: -46.6, webrtc: 'disabled' } as const;
  const fp: Fingerprint = { ...place, languages: [...place.languages], timezone: ' america/sao_paulo ', seed: 77, userAgent: 'meu', cpuCores: 6, memoryGb: null, webglVendor: 'Fabricante', webglRenderer: 'Placa', canvasNoise: false, audioNoise: false };
  assert.deepEqual(toCreate('given', fp), { ...fp, ...place }, 'o que está na tela, com o fuso escrito como o navegador aceita');
  // Quem definiu e voltou atrás não leva a placa nem o user agent que deixou nos campos.
  for (const how of ['auto', 'random'] as const) assert.deepEqual(toCreate(how, fp), { ...FINGERPRINT, ...place }, how);
  assert.deepEqual(toCreate('auto', FINGERPRINT), FINGERPRINT);
  const kinds: Record<NewIdentity, true> = { auto: true, random: true, given: true };
  assert.deepEqual(Object.keys(kinds), /pub enum NewIdentity \{([^}]*)\}/.exec(read('crates/core/src/model.rs'))![1].match(/^    \w+(?=,)/gm)!.map((x) => x.trim().toLowerCase()));
});

// A janela dizia que cada um tinha a sua assinatura com as variações desligadas, quando os sites veem todos iguais.
test('só promete uma assinatura própria quando ela chega aos sites', () => {
  assert.ok(ownSignature(FINGERPRINT, false));
  assert.ok(!ownSignature(FINGERPRINT, true), 'o Firefox não usa a assinatura');
  for (const off of [{ canvasNoise: false }, { audioNoise: false }]) assert.ok(!ownSignature({ ...FINGERPRINT, ...off }, false), JSON.stringify(off));
  assert.match(read('ui/src/pages/Profiles.tsx'), /ownSignature\(fp, firefox\) && t\('Só a assinatura/);
});

// Sem o proxy antes, o fuso digitado aparecia ao lado da opção do idioma.
test('cada opção do lugar fica ao lado do seu valor', () => {
  assert.match(read('ui/src/pages/Profiles.tsx'), /<div className="cols">\{proxy\}<LocationFields /);
  assert.match(read('ui/src/pages/ProfileEditor.tsx'), /<div className="cols">\s*<Field label=\{t\('Proxy'\)\}(?:(?!<Field)[^])*?<\/Field>\s*<LocationFields /);
});

// "-23,5" virava -235 ou zero, e o perfil dizia estar em outro lugar do mundo.
test('a latitude aceita a vírgula e recusa o que passa do limite', () => {
  assert.deepEqual(['-23,5', '-23.5', ' -23,5 ', '0'].map((x) => readDegrees(x, 90)), [-23.5, -23.5, -23.5, 0]);
  assert.deepEqual(['-235', '', '  ', 'abc', '-', '180', '1,2,3'].map((x) => readDegrees(x, 90)), Array(7).fill(null));
  assert.equal(readDegrees('180', 180), 180);
});

/** Um campo como o da tela: devolve o texto e o valor depois de cada mudança no que está escrito. O valor que muda volta para ele. */
function field(value: number, limits?: Limits) {
  return (text: string) => {
    const next = typed(text, value, limits), changed = next.value !== value;
    value = next.value;
    return [changed ? kept(next.text, value, limits) : next.text, value];
  };
}

// O campo apagava o sinal, ou voltava ao valor de antes a cada tecla.
test('o número pode ser escrito aos poucos, com sinal e vírgula, em todas as línguas', () => {
  for (const id of Object.keys(LANGS) as Lang[]) {
    setLang(id);
    assert.deepEqual(['-', '-6', '-60', '-600', ''].map(field(300)), [['-', 300], ['-6', -6], ['-60', -60], ['-600', -600], ['', -600]], id);
    assert.deepEqual(['1', '1,', '1,5', '1.', '1.5', '1,50'].map(field(0)), [['1', 1], ['1,', 1], ['1,5', 1.5], ['1.', 1], ['1.5', 1.5], ['1,50', 1.5]], id);
    assert.equal(shown(0.5), id === 'en' || id === 'zh' ? '0.5' : '0,5', id);
    for (const n of [0, 0.5, -23.55, 1234.5, 1e6]) assert.equal(readNumber(shown(n)), n, id);
  }
  setLang('pt');
  assert.deepEqual(['0', '25', '2.6', '-4'].map(field(7, { min: 1, max: 20, whole: true })), [['0', 1], ['25', 20], ['2.6', 3], ['-4', 1]]);
  assert.deepEqual([kept('1,50', 4), kept('1,50', 1.5), shown(600, false)], ['4', '1,50', '600'], 'o que muda por fora aparece');
  assert.deepEqual([nudge('1,5', 1.5, 0.5, { max: 10 }), nudge('9,8', 9.8, 0.5, { max: 10 }), nudge('0', 0, -1, { min: 0 }), nudge('-', 3, -1)], [2, 10, 0, 2]);
});

// Em minúsculas ou com espaços, o fuso era salvo assim, e o perfil não abria.
test('o fuso digitado vira o nome que o navegador aceita', () => {
  assert.deepEqual([zoneName(' asia/tokyo '), zoneName('AMERICA/SAO_PAULO')], ['Asia/Tokyo', 'America/Sao_Paulo']);
  // O nome que este recebe muda com a versão do ICU.
  assert.notEqual(zoneName('us/eastern'), 'us/eastern');
  assert.ok(zoneExists(zoneName('us/eastern')));
  assert.deepEqual([zoneName('Nao/Existe'), zoneExists('Nao/Existe'), zoneExists('+09:00'), zoneName(' ')], ['Nao/Existe', false, false, '']);
  const lost = (timezone: string | null, timezoneSource: 'custom' | 'proxy' = 'custom') => zoneLost({ timezone, timezoneSource });
  assert.deepEqual([lost('Nao/Existe'), lost('+09:00'), lost(' asia/tokyo '), lost(''), lost(null), lost('Nao/Existe', 'proxy')], [true, true, false, false, false, false]);
});

// Cookies colados e não importados, ou um lembrete sem data, sumiam ao salvar sem uma palavra.
test('salvar avisa do que ficou pela metade', () => {
  const reminder = (at: string): Reminder => ({ at, text: 'renovar', everyDays: 0, notified: false, againAt: null });
  const left = (cookies: string, r: Reminder | null = null, timezone: string | null = null) => unfinished({ reminder: r, fingerprint: { timezoneSource: 'custom', timezone } }, cookies);
  assert.deepEqual([left(''), left(' \n '), left('', reminder('2026-12-31T09:00')), left('', null, 'asia/tokyo')], [null, null, null, null]);
  assert.deepEqual([left('a=1')?.[0], left('', reminder(''))?.[0], left('', null, 'Nao/Existe')?.[0]], ['Cookies', 'Geral', 'Localização']);
  assert.match(left('a=1')![1], /cookies colados/);
  assert.match(left('', reminder(''))![1], /data do lembrete/);
  assert.match(left('', null, 'Nao/Existe')![1], /fuso Nao\/Existe não existe/);
});

// Uma de VPN posta em todos os perfis tirava do proxy os que o usavam.
test('a extensão que troca o proxy só entra num perfil com proxy se a pessoa escolher', () => {
  const on = (e: Partial<Extension>, p: Partial<Profile> = {}) => hasExtension({ id: 'x', allProfiles: true, controlsProxy: false, ...e } as Extension, { proxyId: null, extensionIds: [], excludedExtensionIds: [], ...p });
  const vpn = { controlsProxy: true };
  assert.deepEqual([on(vpn, { proxyId: 'p' }), on(vpn, { proxyId: 'p', extensionIds: ['x'] }), on(vpn), on(vpn, { excludedExtensionIds: ['x'] })], [false, true, true, false]);
  assert.deepEqual([on({}, { proxyId: 'p' }), on({}, { excludedExtensionIds: ['x'] }), on({ allProfiles: false }), on({ allProfiles: false }, { extensionIds: ['x'] })], [true, false, false, true]);
});

// Mudar o nome de um agendamento desligado o ligava, e o roteiro rodava sem a pessoa pedir.
test('editar um agendamento desligado não o liga, a não ser que ganhe outra data', () => {
  const daily: When = { type: 'daily', time: '09:00', days: [1] }, once = (at: string): When => ({ type: 'once', at });
  const off = (when: When) => ({ enabled: false, when });
  assert.equal(staysOn(off(daily), { ...daily }), false);
  assert.equal(staysOn(off(daily), { ...daily, time: '10:00' }), false);
  assert.equal(staysOn(off(once('2026-01-01T09:00')), once('2026-01-01T09:00')), false);
  assert.equal(staysOn(off(once('2026-01-01T09:00')), once('2027-01-01T09:00')), true);
  assert.deepEqual([staysOn({ enabled: true, when: daily }, daily), staysOn(undefined, daily)], [true, true]);
});

test('o agendamento descrito na tela é o que o núcleo vai rodar', async () => {
  const core = variants(read('crates/core/src/model.rs'), 'When'), kinds = Object.keys(core) as When['type'][], half: When = { type: 'daily', time: '07:30', days: [2] };
  assert.deepEqual([...kinds].sort(), ['daily', 'every', 'monthly', 'once']);
  for (const kind of kinds) assert.deepEqual(Object.keys(turned(half, kind)).filter((k) => k !== 'type').sort(), [...core[kind]].sort(), kind);
  assert.deepEqual([turned(half, 'monthly'), turned({ type: 'every', minutes: 5 }, 'daily')], [{ type: 'monthly', day: 1, time: '07:30' }, { type: 'daily', time: '09:00', days: [] }]);
  assert.deepEqual(turned(half, 'once', new Date(2026, 11, 31, 23, 20).getTime()), { type: 'once', at: '2027-01-01T00:00' });

  // O núcleo conta os dias a partir do domingo.
  assert.match(read('crates/core/src/schedule.rs'), /days\.contains\(&d\.weekday\(\)\.num_days_from_sunday\(\)\)/);
  const days = (say: typeof describe) => [0, 1, 2, 3, 4, 5, 6].map((d) => say({ type: 'daily', time: '21:00', days: [d] }).split(' ')[0].replace(',', ''));
  assert.deepEqual(days(describe), ['Dom', 'Seg', 'Ter', 'Qua', 'Qui', 'Sex', 'Sáb']);
  assert.equal(describe({ type: 'daily', time: '21:00', days: [5, 0] }), 'Dom, Sex às 21:00');
  assert.deepEqual([[], [0, 1, 2, 3, 4, 5, 6]].map((x) => describe({ type: 'daily', time: '09:05', days: x })), ['Todo dia às 09:05', 'Todo dia às 09:05']);
  assert.equal(describe({ type: 'monthly', day: 31, time: '09:00' }), 'Todo dia 31 do mês às 09:00');
  assert.match(describe({ type: 'once', at: '2026-12-25T09:00' }), /25 de dezembro.*09:00/);
  assert.deepEqual([1, 60, 90, 120, 1440].map((minutes) => describe({ type: 'every', minutes })), ['A cada minuto', 'A cada hora', 'A cada 90 minutos', 'A cada 2 horas', 'A cada 24 horas']);

  setLang('en', JSON.parse(read('ui/src/lang/en.json')));
  const { describe: english }: { describe: typeof describe } = await import('../src/when.ts?en' as string);
  assert.deepEqual(days(english), ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']);
  assert.match(english({ type: 'monthly', day: 31, time: '21:00' }), /31.*9:00\sPM/);
  assert.match(english({ type: 'once', at: '2026-12-25T09:00' }), /December 25.*9:00\sAM/);
});

// Com o motor do perfil fora daqui, a tela mostrava o padrão, e o núcleo se recusava a abrir.
test('o motor que a tela mostra é o que o núcleo vai abrir', () => {
  const rust = read('crates/core/src/engines.rs'), rule = rust.slice(rust.indexOf('pub fn resolve(')), rank = [...rule.slice(0, rule.indexOf('\n}\n')).matchAll(/EngineKind::(\w+) => (\d)/g)].sort((a, b) => +a[2] - +b[2]).map((m) => m[1].toLowerCase());
  const data = (kinds: string[], defaultEngineId: string | null = null, missingEngines: string[] = []) => ({ engines: kinds.map((kind) => ({ id: kind, kind })), missingEngines, settings: { defaultEngineId } }) as unknown as Data;
  assert.deepEqual([rank.length, rank.pop()], [6, 'light']);
  for (const i of rank.keys()) assert.equal(engineFor(data(rank.slice(i).reverse()), null)?.id, rank[i]);
  // O leve nunca é uma escolha: o núcleo o tira da conta e o manda à parte.
  assert.match(rule, /let usable = \|e: &Engine\| e\.kind != EngineKind::Light/);
  assert.match(read('src-tauri/src/commands.rs'), /partition\(\|e\| e\.kind == EngineKind::Light\)/);

  assert.equal(engineFor(data(['brave', 'edge'], 'brave'), 'edge')?.id, 'edge');
  assert.equal(engineFor(data(['brave', 'edge'], 'brave'), 'cft-150'), undefined, 'a escolha do perfil não se troca sozinha');
  assert.equal(engineFor(data(['brave', 'chrome'], 'chrome'), null)?.id, 'chrome');
  assert.equal(engineFor(data(['brave', 'chrome'], 'cft-150'), null)?.id, 'brave');
  assert.equal(engineFor(data(['brave', 'chrome'], 'chrome', ['chrome']), null)?.id, 'brave', 'o padrão está na lista, mas os arquivos dele não');
  assert.equal(engineFor(data([]), null), undefined);
});

// O sino esperava a notificação: um lembrete vencido com o app fechado ficava sem sinal.
test('o lembrete vencido mostra o sino mesmo sem a notificação', () => {
  const now = new Date(2026, 11, 31, 9, 0), due = (more: Partial<Reminder>) => isDue({ at: '2026-12-31T09:00', text: '', everyDays: 0, notified: false, againAt: null, ...more }, now);
  assert.deepEqual([due({}), due({ notified: true }), due({ at: '2026-12-31T09:01' }), due({ at: '2027-01-01T08:00' })], [true, true, false, false]);
  assert.deepEqual([due({ againAt: '2026-12-31T10:00' }), due({ againAt: '2026-12-31T08:59' })], [false, true], 'adiado, vale a hora nova');
});

test('gravar começa pelo primeiro perfil aberto na ordem da lista', () => {
  const list = ['a', 'b', 'c'].map((id) => profile(id)), open = (...ids: string[]) => ids.map((profileId) => ({ profileId, headless: profileId === 'a' }));
  assert.equal(firstToRecord(list, new Set(['c', 'a'])), 'a');
  assert.equal(firstToRecord(list, recordable(open('c', 'a', 'b'))), 'b', 'sem janela, não há o que gravar');
  assert.deepEqual([firstToRecord(list, new Set()), firstToRecord([], new Set())], ['a', '']);
});

// O aviso dizia que estava tudo certo com perfis que entraram incompletos.
test('o aviso do backup diz quem ficou incompleto', () => {
  const say = (more: object) => backupText({ path: 'x', bytes: 1, profiles: 3, partial: [], leftOut: [], ...more }, '2 MB');
  const saved = 'Backup de 3 perfis salvo (2 MB).', partial = /Abertos ou com arquivos que não puderam ser lidos: Ana, Bia\./, leftOut = 'Ficaram de fora, por serem locais: Caio.';
  assert.equal(say({}), saved);
  assert.match(say({ partial: ['Ana', 'Bia'] }), partial);
  assert.equal(say({ leftOut: ['Caio'] }), `${saved} ${leftOut}`);
  assert.ok(say({ partial: ['Ana', 'Bia'], leftOut: ['Caio'] }).startsWith(`${saved} ${leftOut} Abertos`));
  setLang('zh');
  assert.ok(say({ leftOut: ['Caio'] }).startsWith(`${saved}Ficaram`), 'em chinês não há espaço entre as frases');
});
