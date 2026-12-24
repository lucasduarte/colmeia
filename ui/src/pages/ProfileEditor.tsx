import { open as pickFile } from '@tauri-apps/plugin-dialog';
import { Copy, Dices, FolderOpen, Lock, LockOpen, Shuffle } from 'lucide-react';
import { useState } from 'react';
import { Avatar } from '../Avatar';
import { ColorField } from '../ColorField';
import { EcoFps, LIMITS } from '../Eco';
import { ExtensionIcon, hasExtension } from '../ExtensionIcon';
import { gap, list, locale, plural, split, t } from '../lang';
import { rich } from '../rich';
import { browserOf } from '../Local';
import { lostEngine } from '../pending';
import { call, useApp } from '../store';
import type { Cleanup, Extension, Fingerprint, Profile, Reminder, Source } from '../types';
import { Button, country, Dialog, engineFor, engineName, Field, IconButton, Toggle, useLeave } from '../ui';
import { splitTags } from './Profiles';

const TABS = { Geral: t('Geral'), Conta: t('Conta'), Abertura: t('Abertura'), Localização: t('Localização'), Identidade: t('Identidade'), Extensões: t('Extensões'), Cookies: t('Cookies') } as const;
const ZONES = Intl.supportedValuesOf('timeZone');
/** O navegador só aplica o nome com as maiúsculas certas. */
const zoneExists = (text: string) => { try { return !/^[+-]/.test(text) && !!new Intl.DateTimeFormat('en', { timeZone: text }); } catch { return false; } };
/** O navegador só aceita as maiúsculas certas, e nomes como US/Eastern não estão na lista. */
const zone = (text: string) => {
  const name = text.trim();
  return ZONES.find((z) => z.toLowerCase() === name.toLowerCase()) ?? (name && zoneExists(name) ? new Intl.DateTimeFormat('en', { timeZone: name }).resolvedOptions().timeZone : name);
};
const lines = (text: string) => text.split('\n').map((x) => x.trim()).filter(Boolean);
const num = (v: string) => (v.trim() === '' || Number.isNaN(+v) ? null : +v);

export function ProfileEditor({ profile, isOpen, onClose }: { profile: Profile; isOpen: boolean; onClose: () => void }) {
  const { data, attempt, notify } = useApp();
  const [p, setP] = useState(profile);
  const [urls, setUrls] = useState(profile.startUrls.join('\n'));
  const [tags, setTags] = useState(profile.tags.join(', '));
  const [sites, setSites] = useState(profile.keepAliveSites.join('\n'));
  const [args, setArgs] = useState(profile.launchArgs.join('\n'));
  const [locking, setLocking] = useState<'set' | 'remove' | null>(null);
  const [langs, setLangs] = useState(profile.fingerprint.languages.join(', '));
  const [tab, setTab] = useState<keyof typeof TABS>('Geral');
  const [cookies, setCookies] = useState('');
  const [site, setSite] = useState('');
  // JSON e Netscape dizem de que site é cada cookie; `nome=valor` não.
  const needsSite = /=/.test(cookies) && !/^\s*[[{#]/.test(cookies) && !/^\S+\s+(TRUE|FALSE)\s/im.test(cookies);
  const fp = p.fingerprint;
  const set = (x: Partial<Profile>) => setP({ ...p, ...x });
  const setFp = (x: Partial<Fingerprint>) => set({ fingerprint: { ...fp, ...x } });
  const engine = engineFor(data, p.engineId);
  const standard = engineFor(data, null);
  const lost = lostEngine(data.engines, p.engineId);
  const major = engine?.version.split('.')[0];
  const firefox = engine?.kind === 'firefox';
  // O Firefox ignora o de outro navegador.
  const wrongUa = !!fp.userAgent && !!engine && fp.userAgent.includes('Firefox/') !== firefox;
  const uaMajor = fp.userAgent?.match(/(?:Chrome|Firefox)\/(\d+)/)?.[1];
  const direct = data.settings.directSites;

  const next: Profile = {
    ...p,
    startUrls: lines(urls), keepAliveSites: p.keepAlive ? lines(sites) : profile.keepAliveSites, launchArgs: lines(args), tags: splitTags(tags),
    reminder: p.reminder?.at ? p.reminder : null,
    fingerprint: { ...fp, languages: langs.split(/\s+/).flatMap(split) },
  };
  const now = JSON.stringify(next);
  const [first] = useState(now);
  const [close, leaving] = useLeave(now !== first || !!cookies.trim(), t('O que você mudou neste perfil ainda não foi salvo.'), onClose);
  const lostZone = fp.timezoneSource === 'custom' && !!fp.timezone?.trim() && !zoneExists(zone(fp.timezone));
  const submit = async () => {
    if (lostZone) { setTab('Localização'); return notify(false, t('O fuso {zone} não existe. Escolha um da lista.', { zone: fp.timezone ?? '' })); }
    if (cookies.trim()) { setTab('Cookies'); return notify(false, t('Os cookies colados ainda não foram importados. Clique em Importar ou apague o texto.')); }
    if (p.reminder && !p.reminder.at) { setTab('Geral'); return notify(false, t('Falta a data do lembrete. Complete a data ou clique em Tirar.')); }
    if (await attempt(() => call('save_profile', { profile: next }), isOpen ? t('Salvo; vale na próxima abertura') : t('Perfil salvo'))) onClose();
  };

  const setAccount = (x: Partial<Profile['account']>) => set({ account: { ...p.account, ...x } });
  // Mudar a data ou o texto faz o lembrete avisar de novo.
  const setReminder = (x: Partial<Reminder>) => set({ reminder: { at: '', text: '', everyDays: 0, ...p.reminder, ...x, notified: false, againAt: null } });
  const copyText = (text: string, done: string) => attempt(() => navigator.clipboard.writeText(text), done);
  const chooseDownloads = () => attempt(async () => { const dir = await pickFile({ directory: true }); if (typeof dir === 'string') set({ downloadDir: dir }); });

  const copy = (netscape: boolean) => attempt(async () => navigator.clipboard.writeText(await call<string>('export_cookies', { id: p.id, netscape })), t('Cookies copiados'));

  const source = (label: string, key: 'timezoneSource' | 'languageSource' | 'geoSource') => (
    <Field label={label}>
      <select value={fp[key]} onChange={(e) => setFp({ [key]: e.target.value as Source })}>
        <option value="proxy">{t('Acompanhar o proxy')}</option><option value="system">{t('Usar o deste computador')}</option><option value="custom">{t('Definir manualmente')}</option>
      </select>
    </Field>
  );

  const setExt = (e: Extension, on: boolean) => {
    const rest = { proxyId: p.proxyId, extensionIds: p.extensionIds.filter((x) => x !== e.id), excludedExtensionIds: p.excludedExtensionIds.filter((x) => x !== e.id) };
    if (hasExtension(e, rest) !== on) rest[on ? 'extensionIds' : 'excludedExtensionIds'].push(e.id);
    set(rest);
  };

  return (
    <Dialog size="wide" title={profile.name} onClose={close} footer={<>{isOpen && <span className="note">{t('Aberto agora: as mudanças valem na próxima abertura.')}</span>}<span className="grow" /><Button onClick={close}>{t('Cancelar')}</Button><Button kind="primary" onClick={submit}>{t('Salvar')}</Button></>}>
      <div className="tabs" role="tablist">{(Object.keys(TABS) as (keyof typeof TABS)[]).map((k) => <button key={k} type="button" role="tab" aria-selected={k === tab} onClick={() => setTab(k)}>{TABS[k]}</button>)}</div>

      {tab === 'Geral' && <div className="cols">
        <Field label={t('Nome')}><input value={p.name} onChange={(e) => set({ name: e.target.value })} /></Field>
        <Field label={t('Grupo')}><select value={p.groupId ?? ''} onChange={(e) => set({ groupId: e.target.value || null })}><option value="">{t('Sem grupo')}</option>{data.groups.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}</select></Field>
        <Field label={t('Motor')} hint={p.local ? t('Um perfil local abre sempre no {browser}, de onde veio.', { browser: browserOf(p.local) }) : t('Ao trocar, os logins vão junto; o resto dos dados fica guardado no motor anterior.')}><select disabled={!!p.local} value={p.engineId ?? ''} onChange={(e) => set({ engineId: e.target.value || null })}><option value="">{standard ? t('Padrão ({engine})', { engine: engineName(standard) }) : t('Padrão')}</option>{lost && <option value={lost}>{t('Motor não instalado')}</option>}{data.engines.map((e) => <option key={e.id} value={e.id}>{engineName(e)}</option>)}</select></Field>
        <ColorField value={p.color} onChange={(color) => set({ color })} />
        <div className="field"><span>{t('Avatar')}</span>
          <div className="row"><Avatar p={p} size={72} /><Button icon={<Shuffle size={15} />} onClick={() => attempt(async () => { const avatar = await call<number>('new_avatar'); setP((now) => ({ ...now, avatar })); })}>{t('Gerar outro')}</Button></div>
        </div>
        <Field label={t('Status')}><select value={p.statusId ?? ''} onChange={(e) => set({ statusId: e.target.value || null })}><option value="">{t('Sem status')}</option>{data.statuses.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}</select></Field>
        <Field label={t('Etiquetas')} hint={t('Separe por vírgula.')}><input value={tags} placeholder={t('br, principal')} onChange={(e) => setTags(e.target.value)} /></Field>
        <Field label={t('Anotações')}><textarea rows={4} value={p.notes} onChange={(e) => set({ notes: e.target.value })} /></Field>
        <div className="field"><span>{t('Lembrete')}</span>
          <div className="row"><input type="datetime-local" aria-label={t('Data e hora do lembrete')} value={p.reminder?.at ?? ''} onChange={(e) => { if (e.target.value || p.reminder) setReminder({ at: e.target.value }); }} />{p.reminder && <Button kind="ghost" onClick={() => set({ reminder: null })}>{t('Tirar')}</Button>}</div>
          {p.reminder && <>
            <input aria-label={t('Texto do lembrete')} placeholder={t('O que fazer')} value={p.reminder.text} onChange={(e) => setReminder({ text: e.target.value })} />
            {/* O aviso do 0 fica fora da frase: dentro dela, o campo poderia trocar de lugar e perder o foco no meio da digitação. */}
            <span className="inline wrap-row">{rich('Repetir a cada {days} dias', { days: <input type="number" min={0} max={3650} aria-label={t('Dias entre lembretes')} value={p.reminder.everyDays} onChange={(e) => setReminder({ everyDays: Math.max(0, Math.round(+e.target.value)) })} /> })}{!p.reminder.everyDays && <span>{t('(0 não repete)')}</span>}</span>
          </>}
        </div>
      </div>}

      {tab === 'Conta' && <>
        <div className="cols">
          <Field label={t('Usuário ou email')}><div className="row"><input autoComplete="off" value={p.account.username} onChange={(e) => setAccount({ username: e.target.value })} /><IconButton label={t('Copiar usuário')} disabled={!p.account.username} onClick={() => copyText(p.account.username, t('Usuário copiado'))}><Copy size={16} /></IconButton></div></Field>
          <Field label={t('Senha')}><div className="row"><input type="password" autoComplete="new-password" value={p.account.password} onChange={(e) => setAccount({ password: e.target.value })} /><IconButton label={t('Copiar senha')} disabled={!p.account.password} onClick={() => copyText(p.account.password, t('Senha copiada'))}><Copy size={16} /></IconButton></div></Field>
          <Field label={t('Chave de dois fatores')} hint={t('A chave do aplicativo autenticador, não o código de 6 números.')}><div className="row"><input type="password" autoComplete="off" value={p.account.totp} onChange={(e) => setAccount({ totp: e.target.value })} /><Button disabled={!p.account.totp} onClick={() => attempt(async () => navigator.clipboard.writeText(await call<string>('totp', { secret: p.account.totp })), t('Código copiado; vale por até 30 segundos'))}>{t('Copiar código')}</Button></div></Field>
        </div>
        <p className="note">{rich('Ficam cifrados neste computador, na sua conta do Windows. Os roteiros usam como <code>{{usuario}}</code>, <code>{{senha}}</code> e <code>{{chave2fa}}</code>. A API e os assistentes de IA não recebem a senha nem a chave.')}</p>
      </>}

      {tab === 'Abertura' && <>
        <div className="cols">
          <Field label={t('Páginas iniciais')} hint={p.reopenTabs ? t('Uma por linha. Abrem quando não há abas da última vez.') : t('Uma por linha.')}><textarea rows={3} value={urls} onChange={(e) => setUrls(e.target.value)} /></Field>
          <Field label={t('Pasta de downloads')} hint={t('Vazio usa uma pasta só deste perfil.')}><div className="row"><input value={p.downloadDir ?? ''} placeholder={t('Pasta do perfil')} onChange={(e) => set({ downloadDir: e.target.value || null })} /><IconButton label={t('Escolher pasta')} onClick={chooseDownloads}><FolderOpen size={16} /></IconButton></div></Field>
          <Toggle label={t('Continuar de onde parou')} hint={t('Reabre as abas da última vez e mantém os logins que o navegador esqueceria ao fechar.')} checked={p.reopenTabs} onChange={(v) => set({ reopenTabs: v })} />
          <Toggle label={t('Sem som')} hint={t('Vale na hora e nas próximas aberturas.')} checked={p.mute} onChange={(v) => set({ mute: v })} />
          <Toggle label={t('Não carregar imagens')} hint={t('Economiza dados do proxy. Alguns sites ficam difíceis de usar.')} checked={p.blockImages} onChange={(v) => set({ blockImages: v })} />
          <Toggle label={t('Bloquear anúncios e rastreadores')} hint={t('Usa a lista escolhida em API e ajustes.')} checked={p.blockAds} onChange={(v) => set({ blockAds: v })} />
          <Toggle label={t('Manter abas ativas')} hint={`${t('Jogos e apps continuam rodando com a aba escondida ou a janela minimizada, e gastam processador como se estivessem na tela. Vale na hora.')}${firefox ? `${gap()}${t('No Firefox, uma janela minimizada para de desenhar; deixe a do jogo atrás das outras.')}` : ''}`} checked={p.keepAlive} onChange={(v) => set({ keepAlive: v })} />
          {p.keepAlive ? <Field label={t('Só nestes sites')} hint={t('Um por linha. Vazio vale para todas as abas.')}><textarea rows={2} value={sites} placeholder={t('jogo.com')} onChange={(e) => setSites(e.target.value)} /></Field> : <span />}
          <Toggle label={t('Modo eco')} hint={`${t('Gasta menos processador: limita os quadros por segundo das páginas e usa os núcleos econômicos. Vale na hora.')}${gap()}${LIMITS}`} checked={p.eco} onChange={(v) => set({ eco: v })} />
          {p.eco ? <EcoFps value={p.ecoFps} onChange={(ecoFps) => set({ ecoFps })} /> : <span />}
          <Field label={t('Ao fechar')} hint={p.cleanup === 'profile' ? t('O perfil some da lista, sem passar pela lixeira.') : p.cleanup === 'data' ? t('Cookies, logins, histórico e downloads da pasta do perfil são apagados toda vez.') : undefined}>
            <select disabled={!!p.local} value={p.cleanup} onChange={(e) => set({ cleanup: e.target.value as Cleanup })}><option value="keep">{t('Guardar tudo')}</option><option value="data">{t('Apagar os dados do navegador')}</option><option value="profile">{t('Apagar o perfil inteiro')}</option></select>
          </Field>
          <Field label={t('Opções extras do navegador')} hint={t('Uma por linha, como --force-dark-mode. As que quebrariam o isolamento são recusadas.')}><textarea rows={2} spellCheck={false} className="mono" value={args} onChange={(e) => setArgs(e.target.value)} /></Field>
        </div>
        {!p.local && <div className="row"><span className="grow"><b>{profile.lock ? t('Este perfil tem senha') : t('Senha para abrir')}</b><small>{profile.lock ? t('Fechado, os dados dele ficam cifrados no disco.') : t('Cifra cookies, logins e histórico no disco sempre que o perfil fecha.')}{isOpen && `${gap()}${t('Feche o perfil para mudar.')}`}</small></span>
          <Button icon={<Lock size={15} />} disabled={isOpen} onClick={() => setLocking('set')}>{profile.lock ? t('Trocar senha') : t('Definir senha')}</Button>
          {profile.lock && <Button icon={<LockOpen size={15} />} disabled={isOpen} onClick={() => setLocking('remove')}>{t('Tirar')}</Button>}
        </div>}
      </>}

      {tab === 'Localização' && <div className="cols">
        <Field label={t('Proxy')} hint={`${t('Se ele não responder, o perfil não abre.')}${!p.proxyId || !direct.length ? '' : `${gap()}${direct.length > 3 ? t('Saem direto, sem ele: {sites} e mais {n}.', { sites: list(direct.slice(0, 3)), n: direct.length - 3 }) : t('Saem direto, sem ele: {sites}.', { sites: list(direct) })}`}`}><select value={p.proxyId ?? ''} onChange={(e) => set({ proxyId: e.target.value || null })}><option value="">{t('Sem proxy')}</option>{data.proxies.map((x) => <option key={x.id} value={x.id}>{x.name}{x.lastCheck?.ok ? ` · ${country(x.lastCheck.countryCode, x.lastCheck.country)}` : ''}</option>)}</select></Field>
        <Field label="WebRTC"><select value={fp.webrtc} onChange={(e) => setFp({ webrtc: e.target.value as Fingerprint['webrtc'] })}><option value="proxy">{t('Só pelo proxy (esconde o IP real)')}</option><option value="real">{t('Normal')}</option><option value="disabled">{t('Desativado')}</option></select></Field>
        {source(t('Fuso horário'), 'timezoneSource')}
        {fp.timezoneSource === 'custom' ? <Field label={t('Fuso')} hint={lostZone ? <span className="warn">{t('Este fuso não existe. Escolha um da lista.')}</span> : undefined}><input list="fusos" value={fp.timezone ?? ''} placeholder={t('America/Sao_Paulo')} onChange={(e) => setFp({ timezone: e.target.value })} onBlur={() => setFp({ timezone: zone(fp.timezone ?? '') })} /><datalist id="fusos">{ZONES.map((z) => <option key={z} value={z} />)}</datalist></Field> : <span />}
        {source(t('Idioma'), 'languageSource')}
        {fp.languageSource === 'custom' ? <Field label={t('Idiomas, em ordem')}><input value={langs} placeholder={t('pt-BR, pt, en')} onChange={(e) => setLangs(e.target.value)} /></Field> : <span />}
        {source(t('Localização'), 'geoSource')}
        {fp.geoSource === 'custom' ? <div className="cols"><Degrees label={t('Latitude')} max={90} value={fp.latitude} onChange={(latitude) => setFp({ latitude })} /><Degrees label={t('Longitude')} max={180} value={fp.longitude} onChange={(longitude) => setFp({ longitude })} /></div> : <span />}
      </div>}

      {tab === 'Identidade' && <>
        <div className="row">
          <Button icon={<Dices size={16} />} onClick={() => attempt(async () => setFp({ ...await call<Fingerprint>('renewed_fingerprint', { fingerprint: fp }), languages: fp.languages }))}>{t('Gerar identidade aleatória')}</Button>
          {!firefox && <span className="dim" title={t('Muda junto com a identidade e decide a variação de imagem e áudio')}>{t('Assinatura {code}', { code: fp.seed.toString(16).padStart(8, '0') })}</span>}
        </div>
        <p className="note">{firefox ? t('No Firefox, só os núcleos mudam.') : t('Troca os núcleos, a memória, a placa de vídeo e a assinatura de imagem e áudio.')}{gap()}{t('Localização e user agent ficam como estão. Só vale depois de salvar.')}{p.lastOpenedAt && `${gap()}${t('Sites em que este perfil já entrou podem pedir login de novo.')}`}</p>
        <div className="cols">
          <Field label={t('Núcleos de CPU')}><select value={fp.cpuCores ?? ''} onChange={(e) => setFp({ cpuCores: num(e.target.value) })}><option value="">{t('Real')}</option>{[2, 4, 6, 8, 10, 12, 16, 20, 24, 32].map((n) => <option key={n}>{n}</option>)}</select></Field>
          {!firefox && <><Field label={t('Memória (GB)')}><select value={fp.memoryGb ?? ''} onChange={(e) => setFp({ memoryGb: num(e.target.value) })}><option value="">{t('Real')}</option>{[2, 4, 8, 16, 32].map((n) => <option key={n}>{n}</option>)}</select></Field>
          <Toggle label={t('Variar imagem (canvas)')} hint={t('Diferencia a assinatura gráfica entre perfis.')} checked={fp.canvasNoise} onChange={(v) => setFp({ canvasNoise: v })} />
          <Toggle label={t('Variar áudio')} hint={t('Diferencia a assinatura de áudio entre perfis.')} checked={fp.audioNoise} onChange={(v) => setFp({ audioNoise: v })} />
          <Field label={t('Fabricante da placa de vídeo')} hint={t('Vazio usa o real.')}><input value={fp.webglVendor ?? ''} placeholder="Google Inc. (NVIDIA)" onChange={(e) => setFp({ webglVendor: e.target.value || null })} /></Field>
          <Field label={t('Placa de vídeo')} hint={t('Vazio usa a real.')}><input value={fp.webglRenderer ?? ''} onChange={(e) => setFp({ webglRenderer: e.target.value || null })} /></Field></>}
        </div>
        {firefox && <p className="note">{t('No Firefox, memória, placa de vídeo, imagem e áudio não se ajustam: ele não informa a memória e já mostra uma placa genérica, igual à de muita gente.')}</p>}
        <Field label={t('User agent')} hint={wrongUa ? <span className="warn">{firefox ? t('Este é de outro navegador e será ignorado pelo Firefox.') : t('Este é do Firefox, e o motor não é. Sites percebem essa diferença.')}</span> : uaMajor && major && uaMajor !== major ? <span className="warn">{t('O motor é a versão {engine} e o user agent diz {agent}. Sites percebem essa diferença.', { engine: major, agent: uaMajor })}</span> : t('Vazio usa o do próprio motor, que é o mais coerente.')}><input value={fp.userAgent ?? ''} onChange={(e) => setFp({ userAgent: e.target.value || null })} /></Field>
      </>}

      {tab === 'Extensões' && (data.extensions.length === 0 ? <p>{t('Nenhuma extensão instalada. Adicione na página Extensões.')}</p> : <>
        <ul className="list">{data.extensions.map((x) => <li key={x.id}><ExtensionIcon e={x} /><Toggle label={x.name} hint={x.firefoxOnly && !firefox ? t('Só funciona no Firefox; neste motor ela fica de fora') : x.controlsProxy && p.proxyId ? <span className="warn">{t('Pode tirar a navegação do proxy deste perfil')}</span> : x.allProfiles ? t('Ligada também nos perfis novos') : t('Só nos perfis escolhidos')} checked={hasExtension(x, p)} onChange={(v) => setExt(x, v)} /></li>)}</ul>
      </>)}

      {tab === 'Cookies' && <>
        <p className="note">{t('Cookies dão acesso às contas logadas. Trate o texto exportado como uma senha.')}</p>
        <Field label={t('Importar')} hint={t('Aceita JSON (AdsPower, EditThisCookie, Playwright), Netscape (cookies.txt) e nome=valor; outro=valor.')}><textarea rows={7} spellCheck={false} className="mono" value={cookies} onChange={(e) => setCookies(e.target.value)} placeholder={`[{"name":"…","value":"…","domain":".${t('site.com')}"}]`} /></Field>
        {needsSite && <Field label={t('Site dos cookies')} hint={t('O formato nome=valor não diz de onde eles são.')}><input value={site} placeholder={t('site.com')} onChange={(e) => setSite(e.target.value)} /></Field>}
        <div className="row">
          <Button disabled={!cookies.trim() || (needsSite && !site.trim())} onClick={() => attempt(async () => { const n = await call<number>('import_cookies', { id: p.id, content: cookies, site }); setCookies(''); notify(true, isOpen ? plural(n, 'cookie importado', 'cookies importados') : plural(n, '{n} cookie importado; vale na próxima abertura', '{n} cookies importados; vale na próxima abertura')); })}>{t('Importar')}</Button>
          <span className="grow" />
          <Button onClick={() => copy(false)}>{t('Copiar em JSON')}</Button>
          <Button onClick={() => copy(true)}>{t('Copiar em Netscape')}</Button>
        </div>
      </>}
      {leaving}
      {locking && <PasswordEditor id={p.id} name={profile.name} has={!!profile.lock} remove={locking === 'remove'} onClose={() => setLocking(null)} />}
    </Dialog>
  );
}

/** Aceita vírgula ou ponto; o campo de número do navegador engole a vírgula. */
function Degrees({ label, max, value, onChange }: { label: string; max: number; value: number | null; onChange: (v: number | null) => void }) {
  const [text, setText] = useState(value === null ? '' : String(value).replace('.', (0.5).toLocaleString(locale())[1])); // com o separador da língua
  const read = (x: string) => { const n = num(x.replace(',', '.')); return n !== null && Math.abs(n) <= max ? n : null; };
  return (
    <Field label={label} hint={text.trim() && read(text) === null ? <span className="warn">{t('Um número de -{max} a {max}.', { max })}</span> : undefined}>
      <input inputMode="decimal" value={text} onChange={(e) => { setText(e.target.value); onChange(read(e.target.value)); }} />
    </Field>
  );
}

function PasswordEditor({ id, name, has, remove, onClose }: { id: string; name: string; has: boolean; remove: boolean; onClose: () => void }) {
  const { attempt } = useApp();
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [again, setAgain] = useState('');
  const [busy, setBusy] = useState(false);
  const ready = (!has || current) && (remove || (next.length >= 4 && next === again));
  const submit = async () => {
    setBusy(true);
    const ok = await attempt(() => call('set_password', { id, current: has ? current : null, new: remove ? null : next }), remove ? t('O perfil ficou sem senha') : t('Senha definida; os dados estão cifrados'));
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog title={remove ? t('Tirar a senha de {name}', { name }) : t('Senha de {name}', { name })} onClose={() => !busy && onClose()} footer={<><Button disabled={busy} onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!ready || busy} onClick={submit}>{busy ? t('Aguarde') : remove ? t('Tirar senha') : t('Definir senha')}</Button></>}>
      {has && <Field label={t('Senha atual')}><input type="password" autoComplete="off" value={current} onChange={(e) => setCurrent(e.target.value)} /></Field>}
      {!remove && <>
        <Field label={t('Senha nova')} hint={t('Pelo menos 4 caracteres; quanto maior, melhor.')}><input type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} /></Field>
        <Field label={t('Repita a senha')} hint={again && again !== next ? <span className="warn">{t('As senhas estão diferentes.')}</span> : undefined}><input type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} /></Field>
        <p className="alert">{t('Se você esquecer esta senha, os dados do perfil não podem ser recuperados, nem pelo backup.')}</p>
        <p className="note">{t('Roteiros e agendamentos não abrem um perfil com senha; deixe-o aberto antes. A aba Conta não é protegida por esta senha.')}</p>
      </>}
    </Dialog>
  );
}
