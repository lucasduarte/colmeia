import { AppWindow, ChevronLeft, ChevronRight, Leaf, LoaderCircle, Maximize2, Minimize2 } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { Avatar } from '../Avatar';
import { EcoButton, ecoOf, EcoTag, type EcoTarget } from '../Eco';
import { colon, plural, t } from '../lang';
import { jpeg, usePhoto, usePhotos, type Open } from '../photos';
import { LocalTag } from '../Local';
import { HiddenTag } from '../Hide';
import { SoloButton, SoundButton } from '../Sound';
import { call, useApp } from '../store';
import { Button, Dialog, IconButton, Unread } from '../ui';

const SIZES = { fit: [t('Caber tudo'), 0], small: [t('Pequenas'), 170], medium: [t('Médias'), 300], large: [t('Grandes'), 440] } as const;
const GAP = 10, CAPTION = 34, SMALLEST = 170;

/** Quantas colunas deixam as miniaturas maiores sem precisar rolar. Quando não cabe, rola. */
function fit(n: number, w: number, h: number, wanted: number) {
  const across = (cols: number) => (w - GAP * (cols - 1)) / cols;
  const down = (cols: number) => { const rows = Math.ceil(n / cols); return (h - GAP * (rows - 1)) / rows; };
  const use = (cols: number, height?: number) => ({ cols, width: across(cols), height: height ?? across(cols) / 1.6 + CAPTION });
  if (!wanted) {
    let best = { cols: 1, size: 0 };
    for (let cols = 1; cols <= n; cols++) {
      const size = Math.min(across(cols), (down(cols) - CAPTION) * 1.6);
      if (size > best.size) best = { cols, size };
    }
    if (best.size >= SMALLEST) return use(best.cols, Math.min(down(best.cols), across(best.cols) + CAPTION));
  }
  return use(Math.max(1, Math.floor((w + GAP) / ((wanted || SMALLEST) + GAP))));
}

/** Tudo o que está aberto, lado a lado, sem mexer nas janelas dos navegadores. */
export function Wall({ open, onEco }: { open: Open[]; onEco: (x: EcoTarget) => void }) {
  const { data, sessions, attempt, change: save } = useApp();
  const [look, setLook] = useState(() => {
    const { wallAll, wallSize } = data.settings.look;
    return { all: wallAll, size: (wallSize in SIZES ? wallSize : 'fit') as keyof typeof SIZES };
  });
  const [full, setFull] = useState(false);
  const [zoom, setZoom] = useState<string | null>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });
  const area = useRef<HTMLUListElement>(null);
  const change = (x: Partial<typeof look>) => { const next = { ...look, ...x }; setLook(next); save({ look: { wallAll: next.all, wallSize: next.size } }); };

  useLayoutEffect(() => {
    const seen = new ResizeObserver(([e]) => setBox({ w: e.contentRect.width, h: e.contentRect.height }));
    seen.observe(area.current!);
    return () => seen.disconnect();
  }, []);
  useEffect(() => {
    if (!full) return;
    const press = (e: KeyboardEvent) => { if (e.key === 'Escape' && !e.defaultPrevented && !document.querySelector('dialog[open]')) setFull(false); };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, [full]);

  const opening = data.profiles.filter((p) => sessions.opening.includes(p.id) && !open.some((o) => o.p.id === p.id));
  const every = open.flatMap(({ p, s }) => s.pages.map((t) => ({ p, s, t })));
  const count = (look.all ? every.length : open.length) + opening.length;
  const grid = fit(count, box.w, box.h, SIZES[look.size][1]);
  // Em degraus, para o ajuste fino da janela não mudar o tamanho pedido a cada pixel.
  const { images, front } = usePhotos(open, { width: Math.ceil((grid.width * devicePixelRatio) / 160) * 160, all: look.all, paused: zoom !== null });
  const isFront = (x: (typeof every)[number]) => (front[x.p.id] ?? x.s.pages[0]?.targetId) === x.t.targetId;
  const tiles = look.all ? every : every.filter(isFront);
  const at = tiles.findIndex((x) => x.t.targetId === zoom);
  useEffect(() => { if (zoom && at < 0) setZoom(null); }, [zoom, at]);

  return (
    <section className={full ? 'wall full' : 'wall'} aria-label={t('Tudo o que está aberto')}>
      <div className="row">
        <div className="segmented" role="radiogroup" aria-label={t('Quais abas mostrar')}>{([[true, t('Todas as abas')], [false, t('Só a da frente')]] as const).map(([all, label]) => <button key={label} type="button" role="radio" aria-checked={look.all === all} onClick={() => change({ all })}>{label}</button>)}</div>
        <select aria-label={t('Tamanho das miniaturas')} value={look.size} onChange={(e) => change({ size: e.target.value as typeof look.size })}>{Object.entries(SIZES).map(([k, [label]]) => <option key={k} value={k}>{label}</option>)}</select>
        <span className="dim grow clip">{open.length === 1 ? plural(tiles.length, '{n} aba em 1 perfil', '{n} abas em 1 perfil') : plural(tiles.length, '{n} aba em {profiles} perfis', '{n} abas em {profiles} perfis', { profiles: open.length })}</span>
        <Button icon={full ? <Minimize2 size={15} /> : <Maximize2 size={15} />} title={full ? 'Esc' : t('Esconde o menu e o topo do app')} onClick={() => setFull(!full)}>{full ? t('Voltar') : t('Ocupar o app inteiro')}</Button>
      </div>
      <ul ref={area} style={{ gridTemplateColumns: `repeat(${grid.cols}, minmax(0, 1fr))`, gridAutoRows: grid.height }}>
        {tiles.map((x) => {
          const { p, s, t: page } = x, image = images[page.targetId], title = page.title || page.url || t('Nova aba');
          return (
            <li key={page.targetId} style={{ '--c': p.color } as CSSProperties}>
              <button type="button" className="screen" title={title} aria-label={t('Ampliar {page}, de {name}', { page: title, name: p.name })} onClick={() => setZoom(page.targetId)}>
                {image ? <img src={jpeg(image)} alt="" /> : <span className="dim">{image === null ? t('A página não respondeu') : t('Carregando…')}</span>}
                <LocalTag p={p} />
                <EcoTag p={p} t={page} />
                <HiddenTag s={s} />
              </button>
              <div className="row">
                <Avatar p={p} size={20} off={!isFront(x)} title={isFront(x) ? t('Aba da frente') : t('Aba atrás de outra')} /><b className="clip">{p.name}</b><Unread pages={[page]} /><span className="dim clip grow">{title}</span>
                {!s.headless && <><SoundButton p={p} t={page} /><SoloButton p={p} t={page} /></>}
                <EcoButton p={p} t={page} onClick={() => onEco({ profiles: [p], tab: page })} />
                {!s.headless && <IconButton label={t('Mostrar a janela de {name} em {page}', { name: p.name, page: title })} onClick={() => attempt(() => call('show_page', { id: p.id, target: page.targetId }))}><AppWindow size={15} /></IconButton>}
              </div>
            </li>
          );
        })}
        {opening.map((p) => (
          <li key={p.id} style={{ '--c': p.color } as CSSProperties}>
            <div className="screen"><LoaderCircle className="spin dim" size={22} /></div>
            <div className="row"><Avatar p={p} size={20} off /><b className="clip">{p.name}</b><span className="dim">{t('Abrindo')}</span></div>
          </li>
        ))}
      </ul>
      {at >= 0 && <Zoom {...tiles[at]} onEco={onEco} n={at + 1} of={tiles.length} onStep={(d) => setZoom(tiles[(at + d + tiles.length) % tiles.length].t.targetId)} onClose={() => setZoom(null)} />}
    </section>
  );
}

function Zoom({ p, s, t: page, n, of, onEco, onStep, onClose }: Open & { t: Open['s']['pages'][number]; n: number; of: number; onEco: (x: EcoTarget) => void; onStep: (by: number) => void; onClose: () => void }) {
  const { attempt } = useApp();
  const image = usePhoto(page.targetId, 1600);
  const step = useRef(onStep);
  step.current = onStep;
  useEffect(() => {
    const press = (e: KeyboardEvent) => { if (document.querySelectorAll('dialog[open]').length > 1) return; if (e.key === 'ArrowLeft') step.current(-1); else if (e.key === 'ArrowRight') step.current(1); };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, []);
  return (
    <Dialog size="zoom" title={`${p.name}${colon()}${page.title || page.url || t('Nova aba')}`} onClose={onClose} footer={<>
      <IconButton label={t('Anterior')} disabled={of < 2} onClick={() => onStep(-1)}><ChevronLeft size={18} /></IconButton><span className="dim nowrap">{t('{n} de {total}', { n, total: of })}</span><IconButton label={t('Próxima')} disabled={of < 2} onClick={() => onStep(1)}><ChevronRight size={18} /></IconButton>
      <span className="dim clip grow">{page.url}</span>
      <Button icon={<Leaf size={15} />} onClick={() => onEco({ profiles: [p], tab: page })}>{ecoOf(p, page) ? t('Eco {fps} FPS', { fps: ecoOf(p, page) }) : t('Eco')}</Button>
      {!s.headless && <Button icon={<AppWindow size={15} />} onClick={() => attempt(() => call('show_page', { id: p.id, target: page.targetId }))}>{t('Mostrar a janela')}</Button>}
    </>}>
      {image ? <img src={jpeg(image)} alt={t('Página {page}', { page: page.title || page.url })} /> : <LoaderCircle className="spin dim" size={26} />}
    </Dialog>
  );
}
