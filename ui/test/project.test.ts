import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { LANGS } from '../src/lang.ts';

const read = (path: string) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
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
