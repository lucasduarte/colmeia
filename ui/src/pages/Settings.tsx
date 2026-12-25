import { open as pickFile } from '@tauri-apps/plugin-dialog';
import { Copy, Download, ExternalLink, FolderOpen, KeyRound, SquareTerminal, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { AutoEco } from '../Eco';
import { LANGS, locale, plural, sentences, t } from '../lang';
import { rich } from '../rich';
import { call, useApp, type Patch } from '../store';
import type { Found, Settings } from '../types';
import { Button, Confirm, Dialog, Field, IconButton, Toggle } from '../ui';

const TABS = [['Geral', t('Geral')], ['API', t('API')], ['Assistentes de IA', t('Assistentes de IA')], ['Links', t('Links')], ['Anúncios', t('Anúncios')]] as const;
type Change = (x: Patch, ok?: string) => Promise<boolean>;
interface Props { s: Settings; change: Change }

export function SettingsPage() {
  const { data, change } = useApp();
  const [tab, setTab] = useState<(typeof TABS)[number][0]>('Geral');
  const s = data.settings;
  const Tab = { Geral, API: Api, 'Assistentes de IA': Assistants, Links, 'Anúncios': Ads }[tab];
  return (
    <>
      <header className="page-head"><h1>{t('API e ajustes')}</h1></header>
      <div className="tabs narrow" role="tablist">{TABS.map(([id, label]) => <button key={id} type="button" role="tab" aria-selected={id === tab} onClick={() => setTab(id)}>{label}</button>)}</div>
      <div className="stack narrow"><Tab s={s} change={change} /></div>
    </>
  );
}

const HOTKEYS = [['paste', t('Digitar o texto copiado'), t('Para sites que recusam colar.')], ['pauseSync', t('Pausar ou continuar a sincronia'), ''], ['arrange', t('Organizar as janelas em grade'), ''], ['hide', t('Esconder tudo, ou trazer de volta'), t('Some com as janelas dos perfis e corta o som. Este vale em qualquer programa enquanto houver um perfil aberto.')]] as const;

function Geral({ s, change }: Props) {
  const { data, attempt } = useApp();
  const [memory, setMemory] = useState(s.aliveMinFreeMb);
  const field = <input type="number" min={0} step={256} aria-label={t('Memória livre mínima em megabytes')} value={memory} onChange={(e) => setMemory(Math.max(0, Math.round(+e.target.value)))} onBlur={() => { if (memory !== s.aliveMinFreeMb) change({ aliveMinFreeMb: memory }); }} />;
  return (
    <>
      <div className="card">
        <h2>{t('Funcionamento')}</h2>
        <Field label={t('Língua do app')} hint={t('A que os sites veem é escolhida em cada perfil.')}>
          <select value={s.language} onChange={(e) => change({ language: e.target.value as Settings['language'] })}>
            {Object.entries(LANGS).map(([id, [name]]) => <option key={id} value={id} lang={id}>{name}</option>)}
          </select>
        </Field>
        <Toggle label={t('Perguntar quando o proxy mudar de país')} hint={t('O perfil não abre até você confirmar. Roteiros e agendamentos param nesse perfil e avisam.')} checked={s.guardCountry} onChange={(v) => change({ guardCountry: v })} />
        <Toggle label={t('Mostrar o perfil na janela do navegador')} hint={t('O avatar, o nome e a cor ficam no alto da janela, ao lado dos botões de minimizar e fechar. Os sites não veem.')} checked={s.namePlate} onChange={(v) => change({ namePlate: v })} />
        <Toggle label={t('Poupar o proxy no Brave')} hint={t('Cada perfil novo do Brave baixa uns 40 MB sozinho. Ligado, os perfis com proxy não baixam: o bloqueador de anúncios do Brave fica sem listas, e a lista de certificados revogados não se atualiza. O bloqueio da Colmeia continua. Vale na próxima abertura.')} checked={s.braveSavesProxy} onChange={(v) => change({ braveSavesProxy: v })} />
        <Toggle label={t('Ao fechar a janela, continuar na bandeja')} hint={t('Navegadores e agendamentos seguem funcionando. Para encerrar, clique com o botão direito no ícone ao lado do relógio e escolha Sair.')} checked={s.closeToTray} onChange={(v) => change({ closeToTray: v })} />
      </div>
      <div className="card">
        <h2>{t('Atalhos')}</h2>
        <p className="note">{t('Valem com um navegador da Colmeia na frente. Clique no campo e aperte as teclas; Backspace desliga o atalho.')}</p>
        {HOTKEYS.map(([key, label, hint]) => <div key={key} className="row"><span className="grow">{label}{hint && <small>{hint}</small>}</span><Hotkey label={label} value={s.hotkeys[key]} onChange={(v) => change({ hotkeys: { [key]: v } })} /></div>)}
      </div>
      <div className="card">
        <h2>{t('Abas mantidas ativas')}</h2>
        <Toggle label={t('Suspender na bateria')} hint={t('As abas voltam a ficar ativas quando o computador é ligado na tomada.')} checked={s.aliveSavesBattery} onChange={(v) => change({ aliveSavesBattery: v })} />
        <span className="inline">{s.aliveMinFreeMb ? rich('Suspender com menos de {input} MB de memória livre', { input: field }) : rich('Suspender com menos de {input} MB de memória livre (0 nunca suspende)', { input: field })}</span>
      </div>
      <div className="card">
        <h2>{t('Economia')}</h2>
        <AutoEco />
      </div>
      <div className="card">
        <h2>{t('Dados')}</h2>
        <p className="note">{rich('Tudo fica neste computador, em <code>{dir}</code>.', { dir: data.dataDir })}</p>
        <Button icon={<FolderOpen size={16} />} onClick={() => attempt(() => call('open_folder', { which: 'data' }))}>{t('Abrir pasta do app')}</Button>
        <ProfilesFolder />
      </div>
    </>
  );
}

interface Moved { dir: string; profiles: number; leftover: string | null }

/** Onde ficam os dados dos navegadores. O resto do app continua na pasta dele. */
function ProfilesFolder() {
  const { data, sessions, downloads, attempt, notify } = useApp();
  // `null` é a pasta do app.
  const [to, setTo] = useState<{ dir: string | null } | undefined>();
  const [busy, setBusy] = useState(false);
  const pick = async () => { const dir = await pickFile({ directory: true }); if (typeof dir === 'string') setTo({ dir }); };
  const move = async () => {
    setBusy(true);
    const ok = await attempt(async () => {
      const m = await call<Moved>('move_profiles', { dir: to!.dir, without: false });
      notify(true, sentences(
        t('Os perfis agora ficam em {dir}.', { dir: m.dir }),
        m.leftover && t('Uma cópia antiga ficou em {dir}, porque algum programa a estava usando; pode apagar.', { dir: m.leftover }),
      ), { stay: !!m.leftover });
    });
    setBusy(false);
    if (ok) setTo(undefined);
  };
  const forget = async () => {
    setBusy(true);
    if (await attempt(() => call('move_profiles', { dir: to!.dir, without: true }), t('Pasta alterada'))) setTo(undefined);
    setBusy(false);
  };
  // Sem o disco, espera ele voltar: ninguém avisa o app.
  useEffect(() => {
    if (data.profilesReady) return;
    let timer = 0, gone = false;
    const look = async () => { await call('look_for_profiles').catch(() => {}); if (!gone) timer = window.setTimeout(look, 3000); };
    look();
    return () => { gone = true; clearTimeout(timer); };
  }, [data.profilesReady]);
  const open = sessions.running.length;
  return (
    <>
      <Field label={t('Pasta dos perfis')} hint={t('Onde ficam os dados dos navegadores: logins, abas, cache e downloads. Pode ser em outro disco. Não use uma pasta do OneDrive ou do Google Drive: a cópia na nuvem é o backup que faz.')}>
        <div className="row"><input readOnly value={data.profilesDir} /><Button onClick={pick}>{t('Mudar…')}</Button>{!data.ownProfilesDir && <Button onClick={() => setTo({ dir: null })}>{t('Voltar à pasta do app')}</Button>}<Button icon={<FolderOpen size={16} />} disabled={!data.profilesReady} onClick={() => attempt(() => call('open_folder', { which: 'profiles' }))}>{t('Abrir')}</Button></div>
      </Field>
      {!data.profilesReady && <p className="alert">{t('Essa pasta não está acessível, e os perfis não abrem sem ela. Conecte o disco. Se a letra dele mudou, use Mudar… e escolha a mesma pasta.')}</p>}
      {to && <Dialog title={t('Mudar a pasta dos perfis')} onClose={() => !busy && setTo(undefined)} footer={<><Button disabled={busy} onClick={() => setTo(undefined)}>{t('Cancelar')}</Button>{!data.profilesReady && <Button kind="danger" disabled={busy} onClick={forget}>{t('Começar sem os dados antigos')}</Button>}<Button kind="primary" disabled={busy || open > 0} onClick={move}>{!busy ? t('Mudar pasta') : downloads.perfis < 100 ? t('Copiando {percent}%', { percent: downloads.perfis }) : t('Mudando')}</Button></>}>
        <p className="note clip">{to.dir ?? data.dataDir}</p>
        {data.profilesReady ? <p>{t('Os dados dos perfis que já existem vão para lá. Em outro disco isso pode levar alguns minutos, e os originais só são apagados depois que a cópia termina.')}</p>
          : <p>{t('A pasta atual não está acessível. Se os perfis já estão na que você escolheu, use Mudar pasta. Sem os dados antigos, cada perfil abre do zero, sem logins.')}</p>}
        {open > 0 && <p className="alert">{open === 1 ? t('Feche o navegador aberto para continuar.') : plural(open, 'Feche o {n} navegador aberto para continuar.', 'Feche os {n} navegadores abertos para continuar.')} <Button onClick={() => attempt(() => call('close_everything'))}>{t('Fechar todos')}</Button></p>}
      </Dialog>}
    </>
  );
}

/** O que foi digitado e ainda não foi salvo continua aqui ao trocar de aba, de página ou de língua, que recarrega a tela. */
function useDraft(name: string, saved: string) {
  const key = `rascunho:${name}`;
  const [text, set] = useState(() => sessionStorage.getItem(key) ?? saved);
  const write = (t: string) => { set(t); if (t === saved) sessionStorage.removeItem(key); else sessionStorage.setItem(key, t); };
  return [text, write, () => sessionStorage.removeItem(key)] as const;
}

const Down = () => <p className="alert">{t('Está ligada, mas fora do ar agora. A porta pode estar em uso por outro programa. O app tenta de novo a cada meio minuto, ou escolha outra porta.')}</p>;

function Hotkey({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return <input readOnly className="hotkey" aria-label={label} value={value || t('Desligado')} onKeyDown={(e) => {
    if (e.key === 'Tab' || e.key === 'Escape') return;
    e.preventDefault();
    if (e.key === 'Backspace' || e.key === 'Delete') return onChange('');
    // `code` não muda com Shift nem com o AltGr, que também chega como Ctrl+Alt.
    const key = /^(?:Key|Digit)(.)$/.exec(e.code)?.[1] ?? /^F\d{1,2}$/.exec(e.code)?.[0];
    if (key) onChange([e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', key].filter(Boolean).join('+'));
  }} />;
}

function Port({ s, change }: Props) {
  const [port, setPort] = useState(s.apiPort);
  return <Field label={t('Porta')}><div className="row"><input type="number" min={1024} max={65535} value={port} onChange={(e) => setPort(+e.target.value)} /><Button disabled={port === s.apiPort || port < 1024 || port > 65535} onClick={() => change({ apiPort: port }, t('Porta alterada'))}>{t('Aplicar')}</Button></div></Field>;
}

function Token({ value, hint, renew }: { value: string; hint: string; renew: () => void }) {
  const { attempt } = useApp();
  const [asking, setAsking] = useState(false);
  return (
    <>
      <Field label={t('Token')} hint={hint}><div className="row"><input readOnly type="password" value={value} /><IconButton label={t('Copiar token')} onClick={() => attempt(() => navigator.clipboard.writeText(value), t('Token copiado'))}><Copy size={16} /></IconButton><IconButton label={t('Gerar outro token')} onClick={() => setAsking(true)}><KeyRound size={16} /></IconButton></div></Field>
      {asking && <Confirm title={t('Gerar outro token?')} action={t('Gerar token')} onClose={() => setAsking(false)} onConfirm={renew}><p>{t('O que usa o token atual para de funcionar até você trocar.')}</p></Confirm>}
    </>
  );
}

const RemoteDelete = ({ s, change }: Props) => <Toggle label={t('Permitir apagar')} hint={t('Deixa a API e os assistentes mandarem perfis para a lixeira e apagarem grupos e proxies. Apagar de vez continua só aqui no app.')} checked={s.remoteDelete} onChange={(v) => change({ remoteDelete: v })} />;

function Api({ s, change }: Props) {
  const { data } = useApp();
  const [hook, setHook, saved] = useDraft('hook', s.hookUrl);
  const example = `import { chromium } from 'playwright';

const api = 'http://127.0.0.1:${s.apiPort}';
const headers = { Authorization: 'Bearer ' + process.env.COLMEIA_TOKEN };

const [profile] = await (await fetch(api + '/profiles', { headers })).json();
const { ws } = await (await fetch(api + '/profiles/' + profile.id + '/open', { method: 'POST', headers })).json();

const browser = await chromium.connectOverCDP(ws);
const page = browser.contexts()[0].pages()[0];
await page.goto('https://example.com');`;
  return (
    <>
      <div className="card">
        <h2>{t('API local')}</h2>
        <Toggle label={t('Ligar a API')} hint={t('Para Puppeteer, Playwright, Selenium ou seus scripts. Só aceita conexões deste computador, com o token.')} checked={s.apiEnabled} onChange={(v) => change({ apiEnabled: v })} />
        {s.apiEnabled && !data.apiUp && <Down />}
        <div className="cols">
          <Port key={s.apiPort} s={s} change={change} />
          {s.apiEnabled && <Token value={s.apiToken} hint={t('Quem tem o token controla seus perfis.')} renew={() => change({ apiToken: '' }, t('Token novo gerado'))} />}
        </div>
        {s.apiEnabled && <>
          <RemoteDelete s={s} change={change} />
          <h3>{t('Exemplo com Playwright')}</h3>
          {data.engines.some((e) => e.kind === 'firefox') && <p className="note">{rich('Perfis no Firefox abrem e obedecem às outras chamadas, mas não devolvem <code>ws</code>: o Playwright e o Puppeteer só se ligam aos perfis com motor Chromium.')}</p>}
          <pre>{example}</pre>
        </>}
      </div>
      <div className="card">
        <h2>{t('Avisar outro programa')}</h2>
        <Field label={t('Endereço chamado quando um perfil abre ou fecha')} hint={t('Recebe um POST em JSON com o evento, o perfil e o endereço de depuração. Vazio não chama nada.')}><div className="row"><input value={hook} placeholder="http://localhost:3000/colmeia" onChange={(e) => setHook(e.target.value)} /><Button disabled={hook.trim() === s.hookUrl} onClick={async () => { if (await change({ hookUrl: hook.trim() }, hook.trim() ? t('Endereço salvo') : t('Aviso desligado'))) saved(); }}>{t('Aplicar')}</Button></div></Field>
      </div>
    </>
  );
}

const ACCESS = { read: [t('Só ver'), t('Lista perfis e roteiros e lê as páginas abertas.')], write: [t('Ver e organizar'), t('Também cria e altera perfis, abre, fecha e navega.')], full: [t('Tudo'), t('Também clica, digita, executa roteiros e JavaScript nas páginas, com as contas que estiverem logadas.')] } as const;

function Assistants({ s, change }: Props) {
  const { data, attempt } = useApp();
  const [info, setInfo] = useState<{ list: Found[]; server: { command: string; args: string[] } } | null>(null);
  const [request, setRequest] = useState('');
  // Quem saiu daqui para instalar um assistente volta e já o encontra.
  useEffect(() => {
    // Sem `attempt`, que apagaria da tela um erro que a pessoa ainda não leu.
    const refresh = () => call<NonNullable<typeof info>>('assistants').then(setInfo, () => {});
    refresh();
    window.addEventListener('focus', refresh);
    return () => window.removeEventListener('focus', refresh);
  }, []);
  const url = `http://127.0.0.1:${s.apiPort}/mcp`;
  const copy = (text: string, ok: string) => attempt(() => navigator.clipboard.writeText(text), ok);
  const command = (token: string) => `claude mcp add --transport http colmeia ${url} --header "Authorization: Bearer ${token}"`;
  const file = info && JSON.stringify({ mcpServers: { colmeia: info.server } }, null, 2);
  return (
    <>
      <div className="card">
        <h2>{t('No console, com a sua assinatura')}</h2>
        <p className="note">{t('Usa o plano que você já paga, sem chave de API. A Colmeia abre o programa oficial do assistente numa janela de console, já ligado aos seus perfis. O login é feito nele e fica só nele.')}</p>
        <Field label={t('Primeiro pedido (opcional)')}><textarea rows={2} value={request} placeholder={t('Abra os perfis do grupo Lojas e me diga quais têm mensagem nova')} onChange={(e) => setRequest(e.target.value)} /></Field>
        <ul className="list assistants">{info?.list.map((a) => (
          <li key={a.id}><span className="grow"><b>{a.name}</b><small>{a.plan}{!a.installed && ` · ${t('não instalado')}`}</small></span>
            {a.installed
              ? <Button kind="primary" icon={<SquareTerminal size={15} />} onClick={() => attempt(() => call('open_assistant', { id: a.id, request }))}>{t('Abrir no console')}</Button>
              : <Button icon={<ExternalLink size={15} />} onClick={() => attempt(() => call('assistant_site', { id: a.id }))}>{t('Como instalar')}</Button>}
          </li>
        ))}</ul>
        {s.mcpAccess === 'read' && <p className="note">{rich('No nível <b>Só ver</b>, o assistente lê os perfis e as páginas, mas não abre nem clica em nada. Para ele agir, mude o nível logo abaixo.')}</p>}
        {!s.mcpEnabled && <p className="note">{t('Abrir um assistente liga também o servidor MCP.')}</p>}
        {info?.list.filter((a) => a.alone).map((a) => <p key={a.id} className="note">{t('Dentro de um roteiro, o {name} também trabalha sozinho: use o passo “Pedir à IA”.', { name: a.name })}</p>)}
      </div>
      <div className="card">
        <h2>{t('O que os assistentes podem fazer')}</h2>
        <fieldset className="field"><legend>{t('Nível de acesso')}</legend>
          <div className="choices">{Object.entries(ACCESS).map(([k, [label, hint]]) => <label key={k}><input type="radio" name="acesso" checked={s.mcpAccess === k} onChange={() => change({ mcpAccess: k as Settings['mcpAccess'] })} /><span><b>{label}</b><small>{hint}</small></span></label>)}</div>
        </fieldset>
        <RemoteDelete s={s} change={change} />
        <p className="note">{t('O assistente lê o conteúdo das páginas abertas, e uma página mal-intencionada pode tentar lhe dar ordens. Fique no nível mais baixo que resolva a sua tarefa.')}</p>
      </div>
      <div className="card">
        <h2>{t('Em outros programas')}</h2>
        <Toggle label={t('Ligar o servidor MCP')} hint={t('Claude, Cursor e outros assistentes passam a comandar a Colmeia. Só aceita conexões deste computador, com um token próprio.')} checked={s.mcpEnabled} onChange={(v) => change({ mcpEnabled: v })} />
        {s.mcpEnabled && !data.apiUp && <Down />}
        {s.mcpEnabled && <>
          {file && <>
            <h3>{t('Pelo arquivo de configuração')}</h3>
            <p className="note">{t('Para o Claude Desktop e outros que iniciam o servidor por um comando. Não leva o token e continua valendo se a porta mudar.')}</p>
            <pre>{file}</pre>
            <Button icon={<Copy size={15} />} onClick={() => copy(file, t('Configuração copiada'))}>{t('Copiar configuração')}</Button>
            <h3>{t('Por comandos')}</h3>
            <p className="note">{t('Para scripts e para qualquer assistente que use o terminal. Sem nada depois do nome, o programa lista os comandos liberados.')}</p>
            <pre>{`& "${info.server.command}" list_profiles open=true`}</pre>
            <Button icon={<Copy size={15} />} onClick={() => copy(`& "${info.server.command}"`, t('Comando copiado'))}>{t('Copiar o começo do comando')}</Button>
          </>}
          <h3>{t('Pelo endereço')}</h3>
          <div className="cols"><Port key={s.apiPort} s={s} change={change} /><Token value={s.mcpToken} hint={t('Diferente do token da API.')} renew={() => change({ mcpToken: '' }, t('Token novo gerado'))} /></div>
          <p className="note">{rich('Cadastre um servidor HTTP em <code>{url}</code> com o cabeçalho <code>Authorization: Bearer</code> e o token. No Claude Code, para deixar ligado de vez:', { url })}</p>
          <pre>{command(t('SEU_TOKEN'))}</pre>
          <Button icon={<Copy size={15} />} onClick={() => copy(command(s.mcpToken), t('Comando copiado, com o token'))}>{t('Copiar com o token')}</Button>
        </>}
      </div>
    </>
  );
}

function Links({ s, change }: Props) {
  const { data, attempt } = useApp();
  const [status, setStatus] = useState<{ registered: boolean; default: boolean } | null>(null);
  const [site, setSite] = useState('');
  const [profileId, setProfile] = useState('');
  const refresh = () => call<NonNullable<typeof status>>('browser_status').then(setStatus);
  useEffect(() => { refresh(); window.addEventListener('focus', refresh); return () => window.removeEventListener('focus', refresh); }, []);
  const register = (on: boolean) => {
    const alone = !on && status?.default;
    return attempt(async () => { await call('set_browser', { on }); await refresh(); }, alone ? t('Escolha outro navegador na tela do Windows: sem isso, os links de outros programas não abrem') : undefined);
  };
  const add = async () => { if (await change({ linkRules: [...s.linkRules.filter((r) => r.site !== site.trim()), { site: site.trim(), profileId }] })) { setSite(''); setProfile(''); } };
  return (
    <>
      <div className="card">
        <h2>{t('Navegador padrão do Windows')}</h2>
        <p className="note">{t('Com a Colmeia como navegador padrão, um link clicado no email ou em outro programa pergunta em qual perfil abrir.')}</p>
        {status && <p>{status.default ? t('A Colmeia é o navegador padrão.') : status.registered ? t('Falta escolher a Colmeia na tela de aplicativos padrão do Windows.') : t('A Colmeia não está na lista de navegadores do Windows.')}</p>}
        <div className="row">
          {!status?.default && <Button kind="primary" onClick={() => register(true)}>{t('Escolher no Windows')}</Button>}
          {status?.registered && <Button onClick={() => register(false)}>{t('Sair da lista de navegadores')}</Button>}
        </div>
      </div>
      <div className="card">
        <h2>{t('Sites com perfil certo')}</h2>
        <p className="note">{t('Links destes sites abrem direto no perfil, sem perguntar.')}</p>
        <form className="row" onSubmit={(e) => { e.preventDefault(); add(); }}>
          <input aria-label={t('Site')} placeholder={t('site.com')} value={site} onChange={(e) => setSite(e.target.value)} />
          <select aria-label={t('Perfil')} value={profileId} onChange={(e) => setProfile(e.target.value)}><option value="" disabled>{t('Perfil…')}</option>{data.profiles.filter((p) => !p.deletedAt).map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</select>
          <button type="submit" className="btn" disabled={!site.trim() || !profileId}>{t('Adicionar')}</button>
        </form>
        <ul className="list">{s.linkRules.map((r) => (
          <li key={r.site}><b className="grow clip">{r.site}</b><span className="dim">{data.profiles.find((p) => p.id === r.profileId && !p.deletedAt)?.name ?? t('perfil apagado')}</span>
            <IconButton label={t('Tirar {site}', { site: r.site })} onClick={() => change({ linkRules: s.linkRules.filter((x) => x !== r) })}><Trash2 size={16} /></IconButton></li>
        ))}</ul>
      </div>
    </>
  );
}

const LEVELS = { light: [t('Leve'), t('Anúncios e rastreadores mais comuns; é raro atrapalhar um site.')], normal: [t('Normal##lista'), t('Bloqueia mais, com pouca chance de atrapalhar.')], pro: [t('Forte'), t('Bloqueia bem mais; alguns sites podem precisar de exceção.')], custom: [t('Lista própria'), t('Um arquivo seu: domínios, hosts ou regras ||site^.')] } as const;

/** O tamanho da lista e de quando ela é. */
function listAge({ count: total, hours }: { count: number; hours: number }) {
  const count = total.toLocaleString(locale());
  return hours < 1 ? t('{count} endereços, de agora', { count }) : hours < 48 ? t('{count} endereços, de {hours} h atrás', { count, hours }) : plural(Math.floor(hours / 24), '{count} endereços, de {n} dia atrás', '{count} endereços, de {n} dias atrás', { count });
}

function Ads({ s, change }: Props) {
  const { attempt, notify } = useApp();
  const [info, setInfo] = useState<{ count: number; hours: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [except, setExcept, saved] = useDraft('except', s.blockExceptions.join('\n'));
  const refresh = () => call<typeof info>('blocklist_info').then(setInfo);
  useEffect(() => { setInfo(null); refresh(); }, [s.blockLevel]);
  const own = s.blockLevel === 'custom';
  const update = () => attempt(async () => {
    const file = own ? await pickFile({ filters: [{ name: t('Lista em texto'), extensions: ['txt', 'hosts', 'list'] }] }) : null;
    if (own && typeof file !== 'string') return;
    setBusy(true);
    try { const n = await call<number>('update_blocklist', { file }); notify(true, t('Lista pronta, com {count} endereços', { count: n.toLocaleString(locale()) })); } finally { setBusy(false); }
    await refresh();
  });
  const next = except.split('\n').map((x) => x.trim()).filter(Boolean);
  return (
    <div className="card">
      <h2>{t('Bloqueio de anúncios e rastreadores')}</h2>
      <p className="note">{t('Vale nos perfis com “Bloquear anúncios e rastreadores” ligado, na aba Abertura. Além de limpar a página, economiza dados do proxy.')}</p>
      <fieldset className="field"><legend>{t('Lista')}</legend>
        <div className="choices">{Object.entries(LEVELS).map(([k, [label, hint]]) => <label key={k}><input type="radio" name="lista" checked={s.blockLevel === k} onChange={() => change({ blockLevel: k as Settings['blockLevel'] })} /><span><b>{label}</b><small>{hint}</small></span></label>)}</div>
      </fieldset>
      <div className="row"><Button kind={info ? 'plain' : 'primary'} disabled={busy} icon={own ? <FolderOpen size={15} /> : <Download size={15} />} onClick={update}>{busy ? t('Aguarde') : own ? t('Escolher arquivo') : info ? t('Atualizar agora') : t('Baixar lista')}</Button>
        <span className={info ? 'dim' : 'warn'}>{info ? listAge(info) : own ? t('Nenhum arquivo escolhido: nada está sendo bloqueado.') : t('Ainda não foi baixada: nada está sendo bloqueado.')}</span></div>
      {!own && <p className="note">{t('São as listas da HaGeZi, um projeto aberto com licença GPL-3.0. Depois da primeira vez, a Colmeia as renova sozinha a cada três dias.')}</p>}
      <Field label={t('Nunca bloquear')} hint={t('Um site por linha; vale para os endereços dentro dele.')}><textarea rows={3} value={except} placeholder={t('site.com')} onChange={(e) => setExcept(e.target.value)} /></Field>
      <Button disabled={next.join() === s.blockExceptions.join()} onClick={async () => { if (await change({ blockExceptions: next }, t('Exceções salvas'))) saved(); }}>{t('Salvar exceções')}</Button>
    </div>
  );
}
