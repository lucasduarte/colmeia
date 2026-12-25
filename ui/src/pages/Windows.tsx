import { Copy, Crown, ExternalLink, Eye, EyeOff, FolderDown, GalleryThumbnails, Grid3x3, HeartPulse, LayoutGrid, Layers, Layers2, Leaf, List, Minus, MonitorOff, Pause, Play, RefreshCw, Square, SquareStack, Unlink } from 'lucide-react';
import { useEffect, useState } from 'react';
import { Avatar } from '../Avatar';
import { EcoButton, EcoDialog, EcoTag, type EcoTarget } from '../Eco';
import { HiddenNote, HiddenTag, HideButton } from '../Hide';
import { KitBar, KitDialog } from '../Kits';
import { plural, t } from '../lang';
import { rich } from '../rich';
import { LocalTag } from '../Local';
import { SoloNote, SoundButton } from '../Sound';
import { call, useApp } from '../store';
import { gridColumns, leader } from '../arrange';
import type { Arrange, Monitor, SyncOptions } from '../types';
import { Button, Empty, Field, IconButton, Unread } from '../ui';
import { Alive, Overview } from './Overview';
import { Wall } from './Wall';

const MODES = [['grid', t('Grade'), LayoutGrid], ['cascade', t('Cascata'), Layers], ['stack', t('Pilha'), SquareStack]] as const;

const VIEWS = [['list', t('Lista'), List], ['photos', t('Miniaturas'), GalleryThumbnails], ['wall', t('Lado a lado'), Grid3x3]] as const;

/** `start` pode pedir uma das visualizações. */
export function Windows({ start }: { start?: string }) {
  const { data, sessions, attempt, change, notify } = useApp();
  const [monitors, setMonitors] = useState<Monitor[]>([]);
  const [a, setA] = useState<Arrange>({ mode: 'grid', monitors: [], columns: 0, gap: data.settings.windowGap });
  const [off, setOff] = useState<Set<string>>(new Set());
  const [master, setMaster] = useState('');
  const [typing, setTyping] = useState<Typing>({ value: '', mode: 'same', delayMs: 60, busy: false });
  const [url, setUrl] = useState('');
  const [newTab, setNewTab] = useState(false);
  const [view, setView] = useState(start ?? data.settings.look.windows);
  const [eco, setEco] = useState<EcoTarget | null>(null);
  const [saving, setSaving] = useState(false);
  const show = (v: string) => { setView(v); change({ look: { windows: v } }); };

  const refresh = () => call<Monitor[]>('monitors').then((m) => { setMonitors(m); setA((x) => ({ ...x, monitors: x.monitors.length ? x.monitors.filter((i) => i < m.length) : m.filter((y) => y.primary).map((y) => y.index) })); });
  useEffect(() => { refresh(); }, []);
  const sync = sessions.sync;
  // Quem comandava continua escolhido depois de parar.
  useEffect(() => { if (sync?.master) setMaster(sync.master); }, [sync?.master]);

  // A ordem das janelas segue a ordem da lista de perfis.
  const open = data.profiles.flatMap((p) => { const s = sessions.running.find((r) => r.profileId === p.id); return s ? [{ p, s }] : []; });
  const ids = open.filter(({ p }) => !off.has(p.id)).map(({ p }) => p.id);
  const inGames = new Set(sessions.games.map((g) => g.profileId));
  // As sem janela e as do modo jogos não têm o que esconder; as escondidas não têm o que organizar.
  const movable = open.filter(({ p, s }) => ids.includes(p.id) && !s.headless && !inGames.has(p.id));
  const onScreen = movable.filter(({ s }) => !s.hidden).length;
  const lead = leader({ syncing: sync?.master, chosen: master, ids, onScreen: movable.filter(({ s }) => !s.hidden).map(({ p }) => p.id) });
  const leadName = data.profiles.find((p) => p.id === lead)?.name ?? '';
  const act = (action: string, list = ids) => attempt(() => call('windows_action', { ids: list, action }));

  const toggle = (id: string) => setOff((o) => { const n = new Set(o); if (!n.delete(id)) n.add(id); return n; });
  const roleOf = (id: string) => (sync?.master === id ? t('principal') : !sync?.followers.includes(id) ? '' : sync.out.includes(id) ? t('fora') : sync.paused ? t('pausado') : t('copiando'));
  const keepAlive = (list: string[], on: boolean) => attempt(() => call('patch_profiles', { ids: list, patch: { keepAlive: on } }));
  const allAlive = ids.length > 0 && open.every(({ p }) => p.keepAlive || off.has(p.id));

  if (!open.length && !(view !== 'list' && sessions.opening.length)) return <><header className="page-head"><h1>{t('Janelas')}</h1></header><KitBar />{sessions.opening.length ? <Empty title={t('Abrindo…')} /> : <Empty title={t('Nenhum perfil aberto')}><p>{t('Abra perfis na página Perfis para organizar e controlar as janelas aqui.')}</p></Empty>}</>;

  return (
    <>
      <header className="page-head"><h1>{t('Janelas')}</h1>
        <div className="segmented" role="radiogroup" aria-label={t('Visualização')}>{VIEWS.map(([id, label, Icon]) => <button key={id} type="button" role="radio" aria-checked={view === id} onClick={() => show(id)}><Icon size={15} />{label}</button>)}</div>
        <span className="grow" />
        <Button icon={<HeartPulse size={16} />} disabled={!ids.length} title={t('Jogos e apps continuam rodando em abas escondidas e janelas minimizadas')} onClick={() => keepAlive(ids, !allAlive)}>{allAlive ? t('Não manter ativas') : t('Manter ativas')}</Button>
        <Button icon={<Leaf size={16} />} disabled={!ids.length} title={t('Gasta menos processador e limita os quadros por segundo')} onClick={() => setEco({ profiles: open.filter(({ p }) => ids.includes(p.id)).map(({ p }) => p) })}>{t('Eco')}</Button>
        <span className="icons">
          <IconButton label={t('Salvar conjunto: estes perfis e o lugar das janelas')} disabled={!ids.length} onClick={() => setSaving(true)}><Layers2 size={17} /></IconButton>
          <IconButton label={t('Minimizar')} disabled={!ids.length || sessions.hidden} onClick={() => act('minimize')}><Minus size={17} /></IconButton>
          <IconButton label={t('Mostrar: traz as janelas para a frente')} disabled={!ids.length} onClick={() => act('focus')}><ExternalLink size={17} /></IconButton>
          <IconButton label={onScreen ? plural(onScreen, 'Esconder {n} perfil: somem da tela e da barra de tarefas, e o som continua', 'Esconder {n} perfis: somem da tela e da barra de tarefas, e o som continua') : plural(movable.length, 'Trazer {n} perfil de volta', 'Trazer {n} perfis de volta')} aria-pressed={!onScreen && movable.length > 0} disabled={!movable.length || sessions.hidden} onClick={() => attempt(() => call('hide_profiles', { ids: movable.map(({ p }) => p.id), hidden: onScreen > 0 }))}>{onScreen ? <EyeOff size={17} /> : <Eye size={17} />}</IconButton>
          <IconButton label={data.settings.hotkeys.hide ? t('Esconder tudo e cortar o som ({keys})', { keys: data.settings.hotkeys.hide }) : t('Esconder tudo e cortar o som')} onClick={() => attempt(() => call('hide_all', { hidden: true }))}><MonitorOff size={17} /></IconButton>
        </span>
        <Button kind="danger" icon={<Square size={14} />} disabled={!ids.length} onClick={() => attempt(() => call('close_profiles', { ids }))}>{t('Fechar {n}', { n: ids.length })}</Button>
      </header>
      <KitBar />
      <SoloNote />
      <HiddenNote />
      {sessions.alivePaused && <p className="alert">{sessions.alivePaused === 'bateria' ? t('O computador está na bateria: as abas mantidas ativas estão suspensas até isso passar. Mude em API e ajustes.') : t('Há pouca memória livre: as abas mantidas ativas estão suspensas até isso passar. Mude em API e ajustes.')}</p>}
      {view === 'wall' ? <Wall open={open} onEco={setEco} /> : view === 'photos' ? <Overview open={open} off={off} onToggle={toggle} onAct={act} onAlive={keepAlive} onEco={setEco} roleOf={roleOf} /> : <div className="split">
        <section>
          <h2>{t('Abertas')}</h2>
          <ul className="list windows">
            {open.map(({ p, s }) => {
              const role = roleOf(p.id), page = s.pages[0]?.title || s.pages[0]?.url || t('Nova aba');
              return (
                <li key={p.id}>
                  <input type="checkbox" aria-label={t('Incluir {name}', { name: p.name })} checked={!off.has(p.id)} onChange={() => toggle(p.id)} />
                  <Avatar p={p} />
                  <span className="grow clip"><b>{p.name}</b> <Unread pages={s.pages} /><small>{s.pages.length > 1 ? t('{page} e mais {n}', { page, n: s.pages.length - 1 }) : page}</small>{sync?.lost[p.id] && <small className="warn">{t('Fora do passo: {reason}', { reason: sync.lost[p.id] })}</small>}</span>
                  <LocalTag p={p} />
                  <EcoTag p={p} tabs={s.pages} />
                  {s.headless && <span className="tag">{t('sem janela')}</span>}
                  <HiddenTag s={s} />
                  {role && <span className={sync?.master !== p.id && sync?.out.includes(p.id) ? 'tag warn-tag' : 'tag'}>{role}</span>}
                  {sync?.followers.includes(p.id) && <IconButton label={sync.out.includes(p.id) ? t('Voltar {name} para a sincronia', { name: p.name }) : t('Tirar {name} da sincronia por enquanto', { name: p.name })} aria-pressed={sync.out.includes(p.id)} onClick={() => attempt(() => call('sync_member', { id: p.id, on: sync.out.includes(p.id) }))}><Unlink size={16} /></IconButton>}
                  <IconButton label={t('Abrir downloads de {name}', { name: p.name })} onClick={() => attempt(() => call('open_folder', { which: `downloads:${p.id}` }))}><FolderDown size={16} /></IconButton>
                  <Alive p={p} onAlive={keepAlive} />
                  {!s.headless && <SoundButton p={p} />}
                  <EcoButton p={p} onClick={() => setEco({ profiles: [p] })} />
                  <IconButton label={lead === p.id ? t('Janela principal') : t('Tornar {name} a principal', { name: p.name })} aria-pressed={lead === p.id} disabled={!!sync || off.has(p.id)} onClick={() => setMaster(p.id)}><Crown size={16} /></IconButton>
                  <HideButton p={p} s={s} />
                  <IconButton label={t('Mostrar {name}', { name: p.name })} onClick={() => act('focus', [p.id])}><ExternalLink size={16} /></IconButton>
                </li>
              );
            })}
          </ul>
        </section>
        <section className="stack">
          <div className="card">
            <h2>{t('Organizar')}</h2>
            <MonitorMap monitors={monitors} chosen={a.monitors} count={onScreen} mode={a.mode} columns={a.columns} onToggle={(i) => setA({ ...a, monitors: a.monitors.includes(i) ? (a.monitors.length > 1 ? a.monitors.filter((x) => x !== i) : a.monitors) : [...a.monitors, i] })} />
            <div className="segmented" role="radiogroup" aria-label={t('Disposição')}>{MODES.map(([id, label, Icon]) => <button key={id} type="button" role="radio" aria-checked={a.mode === id} onClick={() => setA({ ...a, mode: id })}><Icon size={15} />{label}</button>)}</div>
            <div className="cols">
              <Field label={t('Colunas')}><select disabled={a.mode !== 'grid'} value={a.columns} onChange={(e) => setA({ ...a, columns: +e.target.value })}><option value={0}>{t('Automático')}</option>{[1, 2, 3, 4, 5, 6, 8].map((n) => <option key={n}>{n}</option>)}</select></Field>
              <Field label={t('Espaço (px)')}><input type="number" min={0} max={60} disabled={a.mode !== 'grid'} value={a.gap} onChange={(e) => setA({ ...a, gap: Math.max(0, +e.target.value) })} /></Field>
            </div>
            <div className="row"><Button kind="primary" disabled={!onScreen} onClick={() => attempt(() => call('arrange', { ids, options: a }))}>{plural(onScreen, 'Organizar {n} janela', 'Organizar {n} janelas')}</Button><IconButton label={t('Detectar monitores de novo')} onClick={refresh}><RefreshCw size={16} /></IconButton></div>
          </div>
          <form className="card" onSubmit={(e) => { e.preventDefault(); attempt(() => call('navigate', { ids, url, newTab })); }}>
            <h2>{t('Abas')}</h2>
            <div className="row"><input aria-label={t('Endereço')} value={url} placeholder={t('Abrir site.com em todas')} onChange={(e) => setUrl(e.target.value)} /><button className="btn" type="submit" disabled={!url.trim() || !ids.length}>{t('Abrir')}</button></div>
            <label className="check"><input type="checkbox" checked={newTab} onChange={(e) => setNewTab(e.target.checked)} /> {t('Em uma nova aba')}</label>
            <Button disabled={!ids.length} title={t('Em cada janela, fica só a aba que está na frente')} onClick={() => attempt(async () => { const n = await call<number>('close_other_tabs', { ids }); notify(true, plural(n, 'aba fechada', 'abas fechadas')); })}>{t('Fechar outras abas')}</Button>
          </form>
          <TypeCard ids={ids} at={typing} set={(x) => setTyping((t) => ({ ...t, ...x }))} />
          <div className="card">
            <h2>{t('Sincronizar')}</h2>
            <p className="note">{t('O que você faz na principal se repete nas outras. Funciona melhor com janelas do mesmo tamanho.')}</p>
            <SyncSettings />
            {sync ? <div className="row wrap-row">
              <Button icon={sync.paused ? <Play size={15} /> : <Pause size={15} />} onClick={() => attempt(() => call('pause_sync', { paused: !sync.paused }))}>{sync.paused ? t('Continuar') : t('Pausar')}</Button>
              <Button icon={<Copy size={15} />} title={t('Abre nas outras as mesmas abas da principal e fecha as que sobram')} onClick={() => attempt(() => call('match_tabs'), t('Abas igualadas às da principal'))}>{t('Igualar abas')}</Button>
              <Button kind="danger" onClick={() => attempt(() => call('stop_sync'))}>{t('Parar')}</Button>
            </div>
              : <Button kind="primary" disabled={ids.length < 2} onClick={() => attempt(() => call('start_sync', { master: lead, followers: ids }), t('Sincronizando com {name}', { name: leadName }))}>{t('Sincronizar a partir de {name}', { name: leadName })}</Button>}
          </div>
        </section>
      </div>}
      {saving && <KitDialog ids={ids} onClose={() => setSaving(false)} />}
      {eco && <EcoDialog {...eco} onClose={() => setEco(null)} />}
    </>
  );
}

const REPEATS = [['mouse', t('Cliques'), t('Nas páginas, nos botões do navegador e nas extensões')], ['scroll', t('Rolagem'), ''], ['keyboard', t('Teclado'), ''], ['urls', t('Endereços'), ''], ['tabs', t('Abas'), '']] as const;

/** Vale na hora, mesmo com a sincronia ligada. */
function SyncSettings() {
  const { data, change: save } = useApp();
  const s = data.settings.sync;
  const [delay, setDelay] = useState([s.delayMinMs, s.delayMaxMs]);
  const change = (sync: Partial<SyncOptions>) => save({ sync });
  const apply = () => { const [delayMinMs, delayMaxMs] = [Math.min(...delay), Math.max(...delay)]; setDelay([delayMinMs, delayMaxMs]); if (delayMinMs !== s.delayMinMs || delayMaxMs !== s.delayMaxMs) change({ delayMinMs, delayMaxMs }); };
  const input = (i: 0 | 1, label: string) => <input type="number" min={0} max={10000} step={50} aria-label={label} value={delay[i]} onBlur={apply} onChange={(e) => setDelay(delay.map((d, j) => (j === i ? Math.max(0, Math.round(+e.target.value)) : d)))} />;
  return (
    <>
      <div className="chips">{REPEATS.map(([k, label, hint]) => <button key={k} type="button" className="chip big" title={hint || undefined} aria-pressed={s[k]} onClick={() => change({ [k]: !s[k] })}>{label}</button>)}</div>
      <span className="inline" title={t('Cada janela espera um tempo sorteado neste intervalo antes de repetir')}>{rich('Atraso de {min} a {max} ms', { min: input(0, t('Atraso mínimo em milissegundos')), max: input(1, t('Atraso máximo em milissegundos')) })}</span>
    </>
  );
}

const TEXTS = {
  same: [t('O mesmo texto em todas'), t('Texto')],
  lines: [t('Uma linha para cada janela'), t('Uma linha por janela, na ordem da lista')],
  random: [t('Uma linha sorteada'), t('Uma opção por linha')],
  number: [t('Um número sorteado'), '1-100'],
} as const;

interface Typing { value: string; mode: keyof typeof TEXTS; delayMs: number; busy: boolean }

/** Digita no campo que estiver selecionado em cada janela. O que foi escrito fica com a página, para trocar de visualização não o apagar. */
function TypeCard({ ids, at: { value, mode, delayMs, busy }, set }: { ids: string[]; at: Typing; set: (x: Partial<Typing>) => void }) {
  const { attempt } = useApp();
  const submit = async () => { set({ busy: true }); await attempt(() => call('type_in', { ids, value, mode, delayMs }), t('Texto digitado')); set({ busy: false }); };
  return (
    <form className="card" onSubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2>{t('Digitar nas janelas')}</h2>
      <p className="note">{t('Vai para o campo que estiver selecionado em cada janela, tecla por tecla.')}</p>
      <div className="cols">
        <select aria-label={t('O que digitar')} value={mode} onChange={(e) => set({ mode: e.target.value as keyof typeof TEXTS })}>{Object.entries(TEXTS).map(([k, [label]]) => <option key={k} value={k}>{label}</option>)}</select>
        <select aria-label={t('Velocidade')} value={delayMs} onChange={(e) => set({ delayMs: +e.target.value })}><option value={0}>{t('De uma vez')}</option><option value={25}>{t('Rápido')}</option><option value={60}>{t('Normal')}</option><option value={150}>{t('Devagar')}</option></select>
      </div>
      {mode === 'number' ? <input aria-label={t('Intervalo')} placeholder={TEXTS.number[1]} value={value} onChange={(e) => set({ value: e.target.value })} /> : <textarea rows={mode === 'same' ? 2 : 4} aria-label={t('Texto')} placeholder={TEXTS[mode][1]} value={value} onChange={(e) => set({ value: e.target.value })} />}
      <button className="btn" type="submit" disabled={!value.trim() || !ids.length || busy}>{busy ? t('Digitando') : plural(ids.length, 'Digitar em {n} janela', 'Digitar em {n} janelas')}</button>
    </form>
  );
}

/** Miniatura dos monitores na posição real, com a quantidade de janelas que cada um recebe. */
function MonitorMap({ monitors, chosen, count, mode, columns, onToggle }: { monitors: Monitor[]; chosen: number[]; count: number; mode: string; columns: number; onToggle: (i: number) => void }) {
  if (!monitors.length) return null;
  const x0 = Math.min(...monitors.map((m) => m.work.x)), y0 = Math.min(...monitors.map((m) => m.work.y));
  const w = Math.max(...monitors.map((m) => m.work.x + m.work.w)) - x0, h = Math.max(...monitors.map((m) => m.work.y + m.work.h)) - y0;
  const order = monitors.filter((m) => chosen.includes(m.index)).map((m) => m.index);
  return (
    <div className="monitors" style={{ aspectRatio: `${w} / ${h}` }}>
      {monitors.map((m) => {
        const slot = order.indexOf(m.index);
        const n = slot < 0 ? 0 : Math.floor(count / order.length) + (slot < count % order.length ? 1 : 0);
        return (
          <button key={m.index} type="button" aria-pressed={slot >= 0} aria-label={m.primary ? plural(n, 'Monitor {number}, principal: {n} janelas', 'Monitor {number}, principal: {n} janelas', { number: m.index + 1 }) : plural(n, 'Monitor {number}: {n} janelas', 'Monitor {number}: {n} janelas', { number: m.index + 1 })} onClick={() => onToggle(m.index)}
            style={{ left: `${((m.work.x - x0) / w) * 100}%`, top: `${((m.work.y - y0) / h) * 100}%`, width: `${(m.work.w / w) * 100}%`, height: `${(m.work.h / h) * 100}%` }}>
            <span className={`cells ${mode}`} style={mode === 'grid' ? { gridTemplateColumns: `repeat(${gridColumns(n, columns, m.work)}, minmax(0, 1fr))` } : undefined}>{Array.from({ length: Math.min(n, mode === 'grid' ? 40 : 12) }, (_, i) => <i key={i} />)}</span>
          </button>
        );
      })}
    </div>
  );
}
