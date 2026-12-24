import { Columns3, Gamepad2, Grid2x2, LoaderCircle, Maximize2, Minimize2, PanelLeft, PanelTop, Rows3, Square, Undo2, X } from 'lucide-react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent } from 'react';
import { Avatar } from '../Avatar';
import { EcoTag } from '../Eco';
import { plural, t } from '../lang';
import { LocalTag } from '../Local';
import { jpeg, usePhotos } from '../photos';
import { SoloButton, SoundButton } from '../Sound';
import { call, useApp } from '../store';
import type { Profile, Running } from '../types';
import { Button, Empty, IconButton, useFront } from '../ui';

const SPLITS = {
  grid: [t('Em grade'), Grid2x2], cols: [t('Lado a lado'), Columns3], rows: [t('Um embaixo do outro'), Rows3],
  left: [t('Um grande à esquerda'), PanelLeft], top: [t('Um grande em cima'), PanelTop], one: [t('Um por vez'), Square],
} as const;
type Split = keyof typeof SPLITS;
type Tab = { p: Profile; s: Running; t: Running['pages'][number] };
interface Placed { targetId: string; now: string; error: string }

/** Quantas colunas deixam os jogos maiores, contando com telas mais largas que altas. */
function columns(n: number, w: number, h: number) {
  let best = { cols: 1, size: 0 };
  for (let cols = 1; cols <= n; cols++) {
    const size = Math.min(w / cols, (h / Math.ceil(n / cols)) * 1.6);
    if (size > best.size) best = { cols, size };
  }
  return best.cols;
}

/** Os jogos escolhidos, dentro do app. O núcleo põe a janela de cada navegador em cima do lugar que esta tela reserva. */
export function Games() {
  const { data, sessions, games, setGames } = useApp();
  const [picking, setPicking] = useState(false);
  const open = data.profiles.flatMap((p) => { const s = sessions.running.find((r) => r.profileId === p.id && !r.headless); return s ? [{ p, s }] : []; });
  const tabs = open.flatMap(({ p, s }) => s.pages.map((t) => ({ p, s, t })));
  const chosen = games.flatMap((id) => tabs.find((x) => x.t.targetId === id) ?? []);
  if (picking || !chosen.length) return <Picker open={open} tabs={tabs} initial={chosen.map((x) => x.t.targetId)} onPlay={(ids) => { setGames(ids); setPicking(false); }} onCancel={picking && chosen.length ? () => setPicking(false) : undefined} />;
  return <Board tabs={chosen} onPick={() => setPicking(true)} />;
}

function Picker({ open, tabs, initial, onPlay, onCancel }: { open: { p: Profile; s: Running }[]; tabs: Tab[]; initial: string[]; onPlay: (ids: string[]) => void; onCancel?: () => void }) {
  const { data, sessions, open: launch } = useApp();
  const [on, setOn] = useState(initial);
  const { images } = usePhotos(open, { width: 480, all: true });
  const picked = on.filter((id) => tabs.some((x) => x.t.targetId === id));
  const closed = data.profiles.filter((p) => !p.deletedAt && !sessions.running.some((r) => r.profileId === p.id) && !sessions.opening.includes(p.id));
  const toggle = (id: string) => setOn((o) => (o.includes(id) ? o.filter((x) => x !== id) : [...o, id]));
  return (
    <>
      <header className="page-head"><h1>{t('Jogos')}</h1><span className="grow" />
        {closed.length > 0 && <select aria-label={t('Abrir um perfil')} style={{ maxWidth: 190 }} value="" onChange={(e) => launch([e.target.value])}><option value="" disabled>{t('Abrir um perfil…')}</option>{closed.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</select>}
        {onCancel && <Button onClick={onCancel}>{t('Voltar aos jogos')}</Button>}
        <Button kind="primary" icon={<Gamepad2 size={16} />} disabled={!picked.length} onClick={() => onPlay(picked)}>{picked.length > 1 ? t('Jogar os {n}', { n: picked.length }) : t('Jogar')}</Button>
      </header>
      {tabs.length > 0 ? <p className="note">{t('Escolha as abas dos jogos. Eles aparecem aqui dentro, sem as barras do navegador, na ordem em que você marcar.')}</p>
        : !sessions.opening.length && <Empty title={t('Nenhum perfil aberto')}><p>{t('Abra o perfil do jogo para trazê-lo para dentro do app.')}</p></Empty>}
      <ul className="picker">
        {tabs.map(({ p, t: page }) => {
          const id = page.targetId, at = picked.indexOf(id), image = images[id], title = page.title || page.url || t('Nova aba');
          return (
            <li key={id} style={{ '--c': p.color } as CSSProperties}>
              <button type="button" className="screen" role="checkbox" aria-checked={at >= 0} aria-label={t('{page}, de {name}', { page: title, name: p.name })} title={title} onClick={() => toggle(id)}>
                {image ? <img src={jpeg(image)} alt="" /> : <span className="dim">{image === null ? t('A página não respondeu') : t('Carregando…')}</span>}
                {at >= 0 && <b className="order">{at + 1}</b>}
              </button>
              <div className="row"><b className="clip">{p.name}</b><span className="dim clip grow">{title}</span></div>
            </li>
          );
        })}
        {sessions.opening.map((id) => <li key={id}><div className="screen"><LoaderCircle className="spin dim" size={22} /></div></li>)}
      </ul>
    </>
  );
}

function Board({ tabs, onPick }: { tabs: Tab[]; onPick: () => void }) {
  const { data, sessions, games, setGames, change, attempt, notify, toasts, dismiss } = useApp();
  const [split, setSplit] = useState<Split>(() => (data.settings.look.games in SPLITS ? data.settings.look.games as Split : 'grid'));
  const [share, setShare] = useState(data.settings.look.gamesShare);
  const [main, setMain] = useState('');
  const [full, setFull] = useState(false);
  const [box, setBox] = useState({ w: 1, h: 1 });
  const area = useRef<HTMLDivElement>(null);
  // Um diálogo do app ficaria atrás das janelas dos jogos.
  const clear = useFront() === document.body;
  const ids = tabs.map((x) => x.t.targetId), key = ids.join();
  const many = tabs.length > 1, mode: Split = many ? split : 'one';
  const big = ids.includes(main) ? main : ids[0];
  const sized = mode === 'left' || mode === 'top';
  const toast = toasts.at(-1);

  // Um perfil aberto por outro programa com o app na bandeja leva a janela embora; na volta, ela entra de novo.
  const missing = sessions.tray ? '' : ids.filter((id) => !sessions.games.some((g) => g.targetId === id)).join();

  const last = useRef({ tabs, clear, games });
  last.current = { tabs, clear, games };
  const work = useRef({ busy: false, again: false, gone: false });
  /** Diz ao núcleo onde fica cada jogo. Os pedidos que chegam durante outro viram um só. */
  const send = useCallback(async () => {
    const w = work.current;
    if (w.busy) { w.again = true; return; }
    w.busy = true;
    do {
      w.again = false;
      const { tabs, clear } = last.current, dpr = devicePixelRatio;
      const tiles = tabs.map(({ p, t }) => {
        const r = area.current?.querySelector(`[data-tab="${t.targetId}"]`)?.getBoundingClientRect();
        const [x, y] = [Math.round((r?.left ?? 0) * dpr), Math.round((r?.top ?? 0) * dpr)];
        return { profileId: p.id, targetId: t.targetId, x, y, w: r ? Math.round(r.right * dpr) - x : 0, h: r ? Math.round(r.bottom * dpr) - y : 0 };
      });
      const done = await call<Placed[]>('show_games', { tiles, shown: clear && !w.gone, here: !w.gone }).catch((e) => { notify(false, String(e)); return []; });
      for (const d of done) {
        if (d.error) notify(false, t('O jogo não coube no app: {error}', { error: d.error }));
        if (d.error || d.now !== d.targetId) setGames((g) => g.flatMap((id) => (id !== d.targetId ? id : d.error ? [] : d.now)));
      }
      const swap = new Map(done.filter((d) => !d.error && d.now !== d.targetId).map((d) => [d.targetId, d.now]));
      const kept = last.current.games, dropped = [...swap.keys()].some((id) => !kept.includes(id));
      // Repetir já, com a lista velha, devolveria a janela que acabou de entrar: a tela nova faz outro pedido.
      if (swap.size && !w.gone && !dropped) w.again = false;
      // Quem já saiu da tela não se redesenha, e um jogo tirado durante a troca precisa ser solto com o código novo dele.
      else if (swap.size) {
        const now = (id: string) => swap.get(id) ?? id;
        last.current.tabs = tabs.filter((x) => kept.includes(x.t.targetId)).map((x) => ({ ...x, t: { ...x.t, targetId: now(x.t.targetId) } }));
        last.current.games = kept.map(now);
        w.again = true;
      }
    } while (w.again);
    w.busy = false;
  }, [notify, setGames]);

  useLayoutEffect(() => { send(); }, [send, key, missing, mode, share, big, full, clear, box]);
  useLayoutEffect(() => {
    const w = work.current;
    w.gone = false;
    const seen = new ResizeObserver(([e]) => setBox({ w: e.contentRect.width, h: e.contentRect.height }));
    seen.observe(area.current!);
    return () => { seen.disconnect(); w.gone = true; send(); };
  }, [send]);
  useEffect(() => {
    if (!full) return;
    const press = (e: KeyboardEvent) => { if (e.key === 'Escape' && !e.defaultPrevented && !document.querySelector('dialog[open]')) setFull(false); };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, [full]);

  const pick = (s: Split) => { setSplit(s); change({ look: { games: s } }); };
  const focus = (id: string) => { if (mode === 'one' || sized) setMain(id); else setGames((g) => [id, ...g.filter((x) => x !== id)]); };
  // Sem jogo nenhum esta tela some, e a despedida dela precisa saber que não sobrou nada.
  const remove = (id: string) => { if (ids.length === 1) last.current.tabs = []; last.current.games = last.current.games.filter((x) => x !== id); setGames((g) => g.filter((x) => x !== id)); };
  const drag = (e: PointerEvent<HTMLDivElement>) => {
    const r = area.current!.getBoundingClientRect();
    const at = mode === 'left' ? (e.clientX - r.left) / r.width : (e.clientY - r.top) / r.height;
    setShare(Math.round(Math.min(0.85, Math.max(0.15, at)) * 100));
  };

  const shown = mode === 'one' ? [big] : sized ? [big, ...ids.filter((x) => x !== big)] : ids;
  const cols = mode === 'grid' ? columns(ids.length, box.w, box.h) : mode === 'cols' ? ids.length : 1;
  const both = `minmax(0, ${share}fr) minmax(0, ${100 - share}fr)`, rest = ids.length - 1;
  const grid: CSSProperties = mode === 'left' ? { gridTemplateColumns: both, gridTemplateRows: `repeat(${rest}, minmax(0, 1fr))` }
    : mode === 'top' ? { gridTemplateRows: both, gridTemplateColumns: `repeat(${rest}, minmax(0, 1fr))` }
      : { gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`, gridTemplateRows: `repeat(${Math.ceil(shown.length / cols)}, minmax(0, 1fr))` };

  return (
    <section className={full ? 'games full' : 'games'} aria-label={t('Jogos')}>
      <div className="row">
        {many && <div className="segmented" role="radiogroup" aria-label={t('Divisão da tela')}>{(Object.keys(SPLITS) as Split[]).map((k) => { const [label, Icon] = SPLITS[k]; return <button key={k} type="button" role="radio" aria-checked={mode === k} aria-label={label} title={label} onClick={() => pick(k)}><Icon size={16} /></button>; })}</div>}
        <ul className="game-tabs">
          {tabs.map(({ p, t: page }) => {
            const id = page.targetId, title = page.title || page.url;
            return (
              <li key={id} style={{ '--c': p.color } as CSSProperties} className={many && (mode === 'one' || sized) && id === big ? 'on' : ''}>
                <button type="button" className="clip" title={many ? `${title}\n${mode === 'one' ? t('Mostrar este') : t('Trazer para o primeiro lugar')}` : title} onClick={() => focus(id)}><Avatar p={p} size={18} /><b>{p.name}</b> <span className="dim">{title}</span></button>
                <LocalTag p={p} /><EcoTag p={p} t={page} />
                {sessions.games.some((g) => g.targetId === id && g.covered) && <Button icon={<Undo2 size={14} />} title={t('Um link abriu outra aba por cima do jogo')} onClick={() => attempt(() => call('uncover_game', { target: id }))}>{t('Voltar ao jogo')}</Button>}
                <SoundButton p={p} t={page} />{many && <SoloButton p={p} t={page} />}
                <IconButton label={t('Devolver {page} para a janela dele', { page: title })} onClick={() => remove(id)}><X size={14} /></IconButton>
              </li>
            );
          })}
        </ul>
        {toast && clear && <p className={toast.ok ? 'said' : 'said bad'} role="status"><span className="clip" title={toast.text}>{toast.text}</span><IconButton label={t('Dispensar')} onClick={() => dismiss(toast.id)}><X size={14} /></IconButton></p>}
        <Button icon={<Gamepad2 size={15} />} onClick={onPick}>{t('Escolher jogos')}</Button>
        <Button icon={full ? <Minimize2 size={15} /> : <Maximize2 size={15} />} title={t('Esconde o menu do app')} onClick={() => setFull(!full)}>{full ? t('Mostrar o menu') : t('Ocupar o app inteiro')}</Button>
      </div>
      <div ref={area} className="board" style={grid}>
        {shown.map((id, i) => {
          const x = tabs.find((y) => y.t.targetId === id)!;
          const spot: CSSProperties = sized && i === 0 ? (mode === 'left' ? { gridRow: `1 / span ${rest}` } : { gridColumn: `1 / span ${rest}` }) : {};
          return <div key={id} data-tab={id} style={spot}><LoaderCircle className="spin" size={22} aria-label={t('Abrindo {page}', { page: x.t.title })} /></div>;
        })}
        {sized && <div className={`divider ${mode}`} role="separator" aria-label={t('Tamanho do jogo grande')} aria-valuenow={share} style={mode === 'left' ? { left: `${share}%` } : { top: `${share}%` }}
          onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)} onPointerMove={(e) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) drag(e); }} onLostPointerCapture={() => change({ look: { gamesShare: share } })} />}
      </div>
      <p className="sr">{plural(shown.length, 'jogo à vista', 'jogos à vista')}</p>
    </section>
  );
}
