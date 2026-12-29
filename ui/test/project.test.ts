import assert from 'node:assert/strict';
import { readdirSync } from 'node:fs';
import { test } from 'node:test';
import { LANGS } from '../src/lang.ts';
import { camel, pieces, read, sources, stretch, structs } from './keys.ts';

const tauri = JSON.parse(read('src-tauri/tauri.conf.json'));

test('a janela deixa arrastar perfis e não recarrega com F5', () => {
  for (const w of tauri.app.windows) {
    assert.equal(w.dragDropEnabled, false, 'com o arrastar do Tauri ligado, o da página não funciona no Windows');
    assert.equal(w.browserAcceleratorKeys, false, 'recarregar jogaria fora o que está sendo editado');
  }
});

const { languages, customLanguageFiles, displayLanguageSelector } = tauri.bundle.windows.nsis;

test('o instalador fala as línguas do app, com o inglês na frente', () => {
  assert.equal(languages[0], 'English');
  assert.deepEqual([...languages].sort(), Object.keys(customLanguageFiles).sort());
  assert.equal(languages.length, Object.keys(LANGS).length);
  assert.equal(displayLanguageSelector, true);
  assert.match(read('src-tauri/instalador.nsh'), /^!define MUI_LANGDLL_ALWAYSSHOW/m, 'quem já tem o app não veria a pergunta');
});

// A barra de tarefas ficou com o ícone antigo depois de uma atualização que só trocou o desenho.
test('no fim da instalação, o Windows relê o ícone', () => {
  const hook = /!macro NSIS_HOOK_POSTINSTALL([^]*?)!macroend/.exec(read('src-tauri/instalador.nsh'))?.[1] ?? '';
  assert.match(hook, /^\s*System::Call 'shell32::SHChangeNotify\(i 0x08000000, /m);
});

// Numa versão nova, o instalador vinha marcado em "Desinstalar antes de instalar": quem só seguia em frente perdia o atalho fixado na barra.
test('a atualização vem marcada para não desinstalar antes', () => {
  const hooks = read('src-tauri/instalador.nsh');
  const name = /^!define MUI_CUSTOMFUNCTION_GUIINIT (\w+)/m.exec(hooks)?.[1];
  assert.ok(name, 'nada roda antes da primeira página');
  assert.match(new RegExp(`Function ${name}\\s([^]*?)FunctionEnd`).exec(hooks)?.[1] ?? '', /^\s*ReadRegStr \$0 SHCTX "\$\{UNINSTKEY\}" "DisplayVersion"\s+nsis_tauri_utils::SemverCompare "\$\{VERSION\}" \$0\s+Pop \$0\s+\$\{If\} \$0 = 1\s+StrCpy \$ReinstallPageCheck 2\s/);
  // O texto do Tauri recomenda desinstalar, o contrário do que vem marcado.
  for (const language of languages) assert.match(/^LangString olderOrUnknownVersionInstalled .*/m.exec(read(`src-tauri/${customLanguageFiles[language]}`))![0], UPDATE[language], language);
});
const UPDATE: Record<string, RegExp> = {
  English: /To update it, leave the option below as it is/, PortugueseBR: /Para atualizar, deixe a opção abaixo como está/, SpanishInternational: /Para actualizarla, deje la opción de abajo como está/,
  French: /Pour la mettre à jour, laissez l'option ci-dessous telle quelle/, German: /Um sie zu aktualisieren, lassen Sie die Auswahl unten unverändert/, Russian: /Чтобы обновить её, оставьте выбор ниже без изменений/, SimpChinese: /要更新，请保持下面的选项不变/,
};

// O número da versão mora em cinco arquivos, e o instalador compara o dele com o do que já está instalado.
test('todos os arquivos dizem a mesma versão', () => {
  const lock = read('Cargo.lock').replaceAll('\r', '');
  const found = { app: tauri.version, tela: JSON.parse(read('ui/package.json')).version, 'package-lock': JSON.parse(read('package-lock.json')).packages.ui.version,
    ...Object.fromEntries([...lock.matchAll(/^name = "(colmeia[\w-]*)"\nversion = "(.+)"/gm)].map((m) => [m[1], m[2]])) };
  assert.equal(Object.keys(found).length, 6);
  const wanted = /^version = "(.+)"/m.exec(read('Cargo.toml'))![1];
  for (const [where, version] of Object.entries(found)) assert.equal(version, wanted, where);
});

const KEPT: Record<string, RegExp> = {
  English: /profiles and logins are kept/, PortugueseBR: /perfis e logins são mantidos/,
  SpanishInternational: /perfiles y los inicios de sesión se conservan/, French: /profils et les connexions sont conservés/, German: /Profile und Anmeldungen bleiben erhalten/, Russian: /профили и входы в аккаунты сохранятся/, SimpChinese: /保留配置文件和登录信息/,
};
for (const language of languages) test(`o desinstalador não promete apagar os dados dos perfis: ${language}`, () => {
  const raw = read(`src-tauri/${customLanguageFiles[language]}`);
  assert.notEqual(raw.charCodeAt(0), 0xfeff, 'o Tauri já põe a marca UTF-8 no começo, e com duas o NSIS não entende a primeira linha');
  const texts = new Map([...raw.matchAll(/^LangString (\w+) \$\{LANG_(\w+)\} "(.+)"\r?$/gm)].filter((m) => m[2] === language.toUpperCase()).map((m) => [m[1], m[3]]));
  assert.match(texts.get('deleteAppData')!, KEPT[language]);
  // O arquivo substitui o do Tauri inteiro: o que faltar aqui apareceria vazio no instalador.
  const all = ['addOrReinstall', 'alreadyInstalled', 'alreadyInstalledLong', 'appRunning', 'appRunningOkKill', 'chooseHowToInstall', 'chooseMaintenanceOption', 'createDesktop', 'deleteAppData',
    'dontUninstall', 'dontUninstallDowngrade', 'failedToKillApp', 'installingWebview2', 'newerVersionInstalled', 'noPermissionToCloseApp', 'older', 'olderOrUnknownVersionInstalled',
    'silentDowngrades', 'unableToUninstall', 'uninstallApp', 'uninstallBeforeInstalling', 'unknown', 'webview2AbortError', 'webview2DownloadError', 'webview2DownloadSuccess', 'webview2Downloading',
    'webview2InstallError', 'webview2InstallSuccess'];
  assert.deepEqual([...texts.keys()].sort(), all.sort());
});

test('o Node pedido é o que o Vite aceita', () => {
  const wanted = JSON.parse(read('package.json')).engines.node;
  assert.equal(wanted, JSON.parse(read('package-lock.json')).packages['node_modules/vite'].engines.node);
});

const COMMANDS = read('src-tauri/src/commands.rs');

/** Os comandos do app, com os argumentos que a tela manda: `true` nos que não podem faltar. */
function commands() {
  const found = new Map([...COMMANDS.matchAll(/#\[tauri::command(?:\(async\))?\]\s*(?:#\[[^\n]*\]\s*)*(?:async )?fn (\w+)\(([\s\S]*?)\)\s*(?:->|\{)/g)].map(([, name, args]) => [name,
    new Map([...args.matchAll(/(?:^|,)\s*(\w+):(?!:)\s*([^,]+)/g)].filter((m) => !/^(Core|tauri::|WebviewWindow)/.test(m[2])).map((m) => [camel(m[1]), !m[2].startsWith('Option<')]))]));
  assert.equal(found.size, COMMANDS.split('#[tauri::command').length - 1, 'há um comando que este teste não soube ler');
  return found;
}

/** As chamadas da tela a um comando: onde estão, o nome e o que mandam. */
function calls(code: string) {
  return [...code.matchAll(/(?<![\w.$])(?:call|invoke)(?:<(?:[^<>()]|<[^<>]*>)*>)?\(/g)].flatMap((m) => {
    const [what, sent = '{}'] = pieces(code, m.index + m[0].length);
    if (what === 'cmd') return []; // a própria `call`
    // Grupos e status dividem a mesma tela, e o comando leva o nome do que ela mostra.
    return (what.includes('${kind}') ? ['group', 'status'] : ['']).map((kind) => ({ at: m.index, name: what.slice(1, -1).replace('${kind}', kind), sent: sent.replace('[kind]', kind) }));
  });
}

// Um nome trocado de um lado só daria erro quando a pessoa apertasse o botão.
test('todo comando que a tela chama existe no app, com os mesmos argumentos', () => {
  const known = commands(), handled = /generate_handler!\[([^\]]+)\]/.exec(COMMANDS)![1].split(',').map((x) => x.trim()).filter(Boolean), wrong: string[] = [], used = new Set<string>();
  for (const { file, code } of sources()) for (const { name, sent } of calls(code)) {
    used.add(name);
    const args = known.get(name), entries = sent.startsWith('{') ? pieces(sent, 1) : [sent], keys = entries.filter((x) => !x.startsWith('...')).map((x) => /^\w+/.exec(x)?.[0] ?? x);
    if (!args) { wrong.push(`${file}: ${name} não existe`); continue; }
    wrong.push(...keys.filter((k) => !args.has(k)).map((k) => `${file}: ${name} não recebe ${k}`));
    if (keys.length === entries.length) wrong.push(...[...args].filter(([k, needed]) => needed && !keys.includes(k)).map(([k]) => `${file}: ${name} sem ${k}`));
  }
  assert.deepEqual(wrong, []);
  assert.deepEqual([...known.keys()].filter((x) => !handled.includes(x)), [], 'faltam em generate_handler!');
  assert.deepEqual([...used].sort(), [...handled].sort(), 'chamados pela tela e oferecidos pelo app');
  assert.ok(used.size > 90 && handled.length > 90, `${used.size} e ${handled.length}`);
});

/** Os campos de um tipo escrito entre chaves, com o tipo de cada um. */
const members = (type: string) => new Map(pieces(type, type.indexOf('{') + 1).map((x) => /^(\w+)\??:\s*([\s\S]+)$/.exec(x)).filter((m) => m !== null).map((m) => [m[1], m[2]]));

// Com um nome diferente em cada lado, o valor aparece vazio ou não é salvo.
test('os tipos da tela têm os mesmos campos que o núcleo manda', () => {
  const typesOf = (file: string) => new Map([...read(`ui/src/${file}`).matchAll(/^(?:export )?interface (\w+) (?=\{)/gm)].map((m) => [m[1], members(m.input.slice(m.index))])), types = typesOf('types.ts');
  const core = readdirSync(new URL('../../crates/core/src/', import.meta.url)).filter((f) => f.endsWith('.rs')).flatMap((f) => structs(read(`crates/core/src/${f}`)));
  const inside = (type: string, field: string) => [...members(types.get(type)!.get(field)!).keys()];
  // Fora destes, um campo que só o núcleo conhece é um que a tela esqueceu.
  const HIDDEN: Record<string, string[]> = { Profile: ['cookiesFrom', 'cookiesEngine'], Settings: ['profilesDir', 'trayTold', 'browserRegistered'], Schedule: ['zoneMinutes'], ProxyCheck: ['latitude', 'longitude'], Local: ['source', 'place'], Found: ['site'] };
  const same = (name: string, fields: string[], struct = name) => {
    const found = core.filter(([n]) => n === struct);
    assert.equal(found.length, 1, `a struct ${struct}`);
    assert.deepEqual([...fields, ...HIDDEN[name] ?? []].sort(), [...found[0][1]].sort(), name);
  };
  const plain = [...types].filter(([name]) => name !== 'Data' && name !== 'Sessions');
  assert.ok(plain.length > 20 && core.length > 40, `${plain.length} e ${core.length}`);
  for (const [name, fields] of plain) same(name, [...fields.keys()]);
  for (const [type, field, struct] of [['Settings', 'look', 'Look'], ['Settings', 'hotkeys', 'Hotkeys'], ['Settings', 'linkRules', 'LinkRule'], ['Run', 'profiles', 'RunProfile'], ['Kit', 'seats', 'Seat'], ['Running', 'pages', 'Page'], ['Sessions', 'sync', 'SyncStatus'], ['Sessions', 'games', 'Playing']]) same(`${type}.${field}`, inside(type, field), struct);
  same('Status', [...types.get('Group')!.keys()]);
  for (const [file, name, struct] of [['profiles.ts', 'BackupInfo', 'BackupInfo'], ['pages/Backup.tsx', 'Restored', 'RestoreInfo'], ['pages/Settings.tsx', 'Moved', 'Moved'], ['pages/Games.tsx', 'Placed', 'Placed'], ['pages/Profiles.tsx', 'Preview', 'Preview']]) same(name, [...typesOf(file).get(name)!.keys()], struct);
  for (const [name, fn] of [['Data', 'load'], ['Sessions', 'sessions']]) {
    const json = COMMANDS.indexOf('json!({', COMMANDS.search(new RegExp(`fn ${fn}\\(`)));
    assert.deepEqual([...types.get(name)!.keys()].sort(), pieces(COMMANDS, json + 'json!({'.length).map((x) => /^"(\w+)":/.exec(x)![1]).sort(), name);
  }
});

/** Apagam sem volta. Um comando novo que comece como eles entra aqui, e a tela pergunta antes de chamá-lo. */
const DESTROYS = ['delete_engine', 'delete_extension', 'delete_group', 'delete_kit', 'delete_proxies', 'delete_schedule', 'delete_script', 'delete_status', 'purge'];
/** Tira um passo da gravação em curso, que a pessoa está vendo e pode refazer. */
const HARMLESS = ['remove_recorded'];
/** Sem ninguém no grupo ou no status, só o nome se perde. */
const DIRECT = 'inside(g.id).length ? setRemoving(g) : remove(g)';

// Um clique em apagar grupo, status ou proxy apagava direto.
test('o que apaga sem volta passa por uma confirmação', () => {
  assert.deepEqual([...commands().keys()].filter((x) => /^(delete|purge|remove|erase|clear|wipe|empty|reset|drop|forget)/.test(x)).sort(), [...DESTROYS, ...HARMLESS].sort());
  const wrong: string[] = [], asked = new Set<string>();
  for (const { file, code } of sources()) {
    const confirms = [...code.matchAll(/onConfirm=\{/g)].map((m) => [m.index, stretch(code, m.index + m[0].length)]);
    const safe = (at: number) => confirms.some(([from, to]) => at > from && at < to);
    for (const { at, name } of calls(code).filter((c) => DESTROYS.includes(c.name))) {
      asked.add(name);
      if (safe(at)) continue;
      // A chamada pode estar numa função com nome: então quem precisa perguntar é quem a usa.
      const [own] = [...code.slice(0, at).matchAll(/const (\w+) = /g)].slice(-1), from = own ? own.index + own[0].length : at, uses = own && stretch(code, from) > at ? [...code.matchAll(new RegExp(`(?<![\\w.])${own[1]}(?=\\(|\\})`, 'g'))] : [];
      if (!uses.length || uses.some((u) => !safe(u.index) && !code.startsWith(DIRECT, u.index - DIRECT.indexOf('remove(')))) wrong.push(`${file}: ${name}`);
    }
  }
  assert.deepEqual(wrong, []);
  assert.deepEqual([...asked].sort(), DESTROYS);
});

// A resposta que chegava depois devolvia o perfil ao que era antes do clique, e o que se digitou no meio sumia.
test('o que chega depois de esperar o núcleo não desfaz o que se digitou no perfil', () => {
  const wrong: string[] = [], pages = read('ui/src/pages/Profiles.tsx'), count = { sets: 0, whole: 0, waits: 0 };
  // `p` e `fp` são os do último desenho da tela: depois de uma espera, já podem ter mudado.
  const old = (x: string) => /(?<![\w.])f?p\b/.test(x.replaceAll('...', ' ')), setters = (x: string) => [...x.matchAll(/(?<![\w.$])(set|setP|setAll|setFp|setAccount|setReminder)\(/g)].map((m) => ({ at: m.index, name: m[1], value: pieces(x, m.index + m[0].length)[0] }));
  // O editor, os campos que ele divide com o perfil novo e a janela do perfil novo.
  for (const code of [read('ui/src/pages/ProfileEditor.tsx'), read('ui/src/FingerprintFields.tsx'), pages.slice(pages.indexOf('function NewProfiles('), pages.indexOf('function Recolor('))]) {
    const all = setters(code);
    for (const { name, value } of all) if (value.includes('await ') || (/^set(P|All)$/.test(name) && (!/^\(\w+\) =>/.test(value) || old(value)))) wrong.push(`${name}(${value})`);
    const waits = [...code.matchAll(/async \([^()]*\) => /g)].map((m) => code.slice(m.index + m[0].length, stretch(code, m.index + m[0].length)));
    for (const body of waits) for (const { at, name, value } of setters(body)) if (body.slice(0, at).includes('await ') && (!/^set(P|Fp)?$/.test(name) || old(value))) wrong.push(`depois de esperar, ${name}(${value})`);
    count.sets += all.length; count.whole += all.filter((x) => /^set(P|All)$/.test(x.name)).length; count.waits += waits.length;
  }
  assert.deepEqual(wrong, []);
  assert.ok(count.sets > 40 && count.whole >= 3 && count.waits > 7, JSON.stringify(count));
});

/** Estes trechos existem no texto, nesta ordem. */
function inOrder(text: string, ...marks: string[]) {
  const at = marks.map((m) => text.indexOf(m));
  assert.ok(at.every((x) => x >= 0), `falta: ${marks[at.indexOf(-1)]}`);
  assert.deepEqual([...at].sort((a, b) => a - b), at, marks.join(' → '));
}

// A nova achava a antiga ainda aberta e desistia. Exercitar isto pediria abrir o app.
test('pedida durante a saída, a Colmeia volta', () => {
  const main = read('src-tauri/src/main.rs').replace(/\/\/.*/g, '');
  const wake = /fn wake\([^)]*\) \{([\s\S]*?)\n\}/.exec(main)![1];
  inOrder(wake, 'is_quitting()', 'AGAIN', 'extend(args', '} else', 'receive(', 'show(');
  assert.match(main, /single_instance::init\(\|handle, args, _\| wake\(handle, &args\)\)/);
  inOrder(main.slice(main.indexOf('RunEvent::Exit)')), 'AGAIN', 'take()', 'single_instance::destroy(handle)', 'Command::new(exe)', '.args(args)', '.spawn()');
});

test('as cores existem e o texto se lê nos dois temas', () => {
  const css = read('ui/src/styles.css'), root = /:root \{([\s\S]*?)\n\}/.exec(css)![1];
  /** Cada cor no tema claro e no escuro. */
  const colors = new Map([...root.matchAll(/--([\w-]+): (?:light-dark\((#\w{6}), (#\w{6})\)|(#\w{6}));/g)].map((m) => [m[1], m[4] ? [m[4], m[4]] : [m[2], m[3]]]));
  assert.equal(colors.size, root.match(/--[\w-]+:/g)!.length, 'cada cor precisa valer nos dois temas');
  const all = [css, ...sources().map((x) => x.code)].join('\n'), given = new Set([...colors.keys(), ...[...all.matchAll(/'--([\w-]+)':/g)].map((m) => m[1])]);
  assert.deepEqual([...new Set([...all.matchAll(/var\(--([\w-]+)/g)].map((m) => m[1]))].filter((x) => !given.has(x)), []);

  const light = (hex: string) => [0.2126, 0.7152, 0.0722].reduce((sum, weight, i) => { const v = parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16) / 255; return sum + weight * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); }, 0);
  const contrast = (a: string, b: string) => { const [x, y] = [light(a), light(b)].sort((m, n) => n - m); return (x + 0.05) / (y + 0.05); };
  const surfaces = ['bg', 'panel', 'side', 'hover', 'pick'];
  for (const [text, backs] of [['ink', surfaces], ['dim', surfaces], ['bad', [...surfaces, 'bad-bg']], ['accent-ink', ['accent']]] as const) for (const back of backs) for (const theme of [0, 1]) {
    const has = contrast(colors.get(text)![theme], colors.get(back)![theme]);
    assert.ok(has >= 4.5, `--${text} sobre --${back} no tema ${theme ? 'escuro' : 'claro'}: ${has.toFixed(2)}`);
  }
  // As etiquetas coloridas têm o par escrito na própria regra.
  const own = [...css.matchAll(/background: light-dark\((#\w{6}), (#\w{6})\); color: light-dark\((#\w{6}), (#\w{6})\)/g)];
  assert.ok(own.length > 1);
  for (const [rule, a, b, c, d] of own) assert.ok(Math.min(contrast(a, c), contrast(b, d)) >= 4.5, rule);
});

// Quem saía da janela sem ler o erro voltava e já não o achava: `attempt` limpa os avisos anteriores, e aqui ninguém pediu nada.
test('voltar para a janela não apaga um erro da tela', () => {
  let found = 0;
  for (const { file, code } of sources()) for (const [, name] of code.matchAll(/window\.addEventListener\('focus', (\w+)\)/g)) {
    const [, body] = new RegExp(`const ${name} = ([^\\n]*)`).exec(code) ?? [];
    assert.ok(body, `${file}: ${name} não foi achada`);
    assert.doesNotMatch(body, /\battempt\(/, file);
    found++;
  }
  assert.ok(found >= 3, `só ${found}`);
});
