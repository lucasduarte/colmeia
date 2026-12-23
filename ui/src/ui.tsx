import { X } from 'lucide-react';
import { memo, useEffect, useId, useRef, useState, useSyncExternalStore, type ButtonHTMLAttributes, type InputHTMLAttributes, type KeyboardEvent as KeyPress, type ReactNode } from 'react';
import { lang, locale, t } from './lang';
import type { Data, Engine } from './types';

export function Button({ kind = 'plain', icon, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { kind?: 'plain' | 'primary' | 'danger' | 'ghost'; icon?: ReactNode }) {
  return <button type="button" className={`btn ${kind}`} {...rest}>{icon}{children}</button>;
}

export function IconButton({ label, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return <button type="button" className="icon-btn" aria-label={label} title={label} {...rest}>{children}</button>;
}

// Com um diálogo aberto, tudo fora dele fica inerte. Os avisos precisam ir para dentro do que está na frente.
const stack: HTMLElement[] = [];
const watchers = new Set<() => void>();
const changed = () => watchers.forEach((f) => f());
const watch = (f: () => void) => { watchers.add(f); return () => { watchers.delete(f); }; };
export const useFront = () => useSyncExternalStore(watch, () => stack.at(-1) ?? document.body);

/** Abre o <dialog> nativo: foco preso, Esc pede para fechar e o fundo fica inerte. */
export function useModal(onClose: () => void) {
  const ref = useRef<HTMLDialogElement>(null);
  const ask = useRef(onClose);
  useEffect(() => { ask.current = onClose; });
  useEffect(() => {
    const d = ref.current!;
    d.showModal();
    stack.push(d);
    changed();
    // Num segundo Esc sem clique no meio, o navegador fecha o diálogo mesmo quando a tela recusa: o pedido não chega a ele.
    const press = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing || e.defaultPrevented || stack.at(-1) !== d) return;
      // Numa busca com texto, o primeiro Esc é do campo: o navegador o usa para limpar.
      if (e.target instanceof HTMLInputElement && e.target.type === 'search' && e.target.value) return;
      e.preventDefault();
      ask.current();
    };
    const back = (e: Event) => { if (e.target === d && stack.includes(d) && !d.open) d.showModal(); };
    document.addEventListener('keydown', press);
    d.addEventListener('close', back);
    return () => { document.removeEventListener('keydown', press); d.removeEventListener('close', back); stack.splice(stack.indexOf(d), 1); changed(); };
  }, []);
  return ref;
}

export function Dialog({ title, onClose, children, footer, size }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; size?: 'wide' | 'editor' | 'zoom' }) {
  const ref = useModal(onClose);
  const id = useId();
  useEffect(() => {
    const d = ref.current!;
    // Sem isto o foco cairia no botão de fechar do cabeçalho.
    (d.querySelector<HTMLElement>('.dialog-body :is(input, textarea, select):not(:disabled)') ?? d.querySelector<HTMLElement>('footer button'))?.focus();
  }, []);
  return (
    <dialog ref={ref} className={size} aria-labelledby={id} onCancel={(e) => { if (e.target !== e.currentTarget) return; /* o de um diálogo de dentro, ou da janela de arquivos */ e.preventDefault(); onClose(); }}>
      <header><h2 id={id}>{title}</h2><IconButton label={t('Fechar')} onClick={onClose}><X size={18} /></IconButton></header>
      <div className="dialog-body">{children}</div>
      {footer && <footer>{footer}</footer>}
    </dialog>
  );
}

export function Confirm({ title, children, action, onConfirm, onClose }: { title: string; children: ReactNode; action: string; onConfirm: () => void; onClose: () => void }) {
  return (
    <Dialog title={title} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="danger" onClick={() => { onConfirm(); onClose(); }}>{action}</Button></>}>
      {children}
    </Dialog>
  );
}

/** Pergunta antes de fechar um diálogo com mudanças que ainda não foram salvas. `text` é a frase inteira, já traduzida. */
export function useLeave(dirty: boolean, text: string, onClose: () => void): [close: () => void, asking: ReactNode] {
  const [leaving, setLeaving] = useState(false);
  return [
    () => (dirty ? setLeaving(true) : onClose()),
    leaving && <Confirm title={t('Descartar as alterações?')} action={t('Descartar')} onClose={() => setLeaving(false)} onConfirm={onClose}><p>{text}</p></Confirm>,
  ];
}

export function Field({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return <label className="field"><span>{label}</span>{children}{hint && <small>{hint}</small>}</label>;
}

export function Toggle({ checked, onChange, label, hint, disabled }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: ReactNode; disabled?: boolean }) {
  return (
    <label className="toggle">
      <input type="checkbox" role="switch" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span><b>{label}</b>{hint && <small>{hint}</small>}</span>
    </label>
  );
}

/** Um número que pode ser escrito aos poucos: apagar tudo ou começar por "-" não muda nada até haver um número. */
export function NumberInput({ value, onChange, min = -Infinity, max = Infinity, whole, step, ...rest }: { value: number; onChange: (v: number) => void; min?: number; max?: number; whole?: boolean } & Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange' | 'min' | 'max'>) {
  // O campo de número do navegador segue a língua do Windows, não a do app, e pode recusar a vírgula: com casas decimais, é um campo comum.
  const decimal = !whole && !Number.isInteger(step);
  const show = (v: number) => (decimal ? String(v).replace('.', (0.5).toLocaleString(locale())[1]) : String(v));
  const [text, setText] = useState(show(value));
  const [last, setLast] = useState(value);
  const read = (t: string) => { const n = parseFloat(t.replace(',', '.')); return Number.isNaN(n) ? null : Math.min(max, Math.max(min, whole ? Math.round(n) : n)); };
  if (value !== last) {
    setLast(value);
    if (read(text) !== value) setText(show(value)); // mudou por fora
  }
  const arrows = (e: KeyPress) => {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
    e.preventDefault();
    const n = Math.min(max, Math.max(min, (read(text) ?? value) + (e.key === 'ArrowUp' ? 1 : -1) * +(step ?? 1)));
    setText(show(n));
    if (n !== value) onChange(n);
  };
  return <input {...(decimal ? { inputMode: 'decimal', onKeyDown: arrows } : { type: 'number', min: Number.isFinite(min) ? min : undefined, max: Number.isFinite(max) ? max : undefined, step: step ?? 1 })} {...rest} value={text}
    onChange={(e) => { setText(e.target.value); const n = read(e.target.value); if (n !== null && n !== value) onChange(n); }} onBlur={(e) => { setText(show(value)); rest.onBlur?.(e); }} />;
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return <div className="empty"><h3>{title}</h3>{children}</div>;
}

const RTF = new Intl.RelativeTimeFormat(locale(), { numeric: 'auto' });
export function ago(iso: string | null): string {
  if (!iso) return t('nunca');
  const s = (new Date(iso).getTime() - Date.now()) / 1000;
  for (const [unit, size] of [['day', 86400], ['hour', 3600], ['minute', 60]] as const) {
    if (Math.abs(s) >= size) return RTF.format(Math.round(s / size), unit);
  }
  return t('agora');
}

const REGIONS = new Intl.DisplayNames(locale(), { type: 'region', fallback: 'code' });
/** O país na língua do app. Quem o informa só responde em inglês: `name` vale quando não veio o código. */
export const country = (code: string, name = code) => (/^[a-z]{2}$/i.test(code) ? REGIONS.of(code) ?? name : name);

/** Avisos não lidos que o site põe no título, como "(3) Caixa de entrada". */
export const unread = (pages: { title: string }[]) => pages.reduce((n, p) => n + Number(/^\s*[([](\d+)\+?[)\]]/.exec(p.title)?.[1] ?? 0), 0);

export function Unread({ pages }: { pages: { title: string }[] }) {
  const n = unread(pages);
  return n > 0 ? <span className="count unread" title={t('Avisos não lidos, contados pelo título das abas')}>{n > 99 ? '99+' : n}</span> : null;
}

const one = (n: number) => n.toLocaleString(locale(), { maximumFractionDigits: 1 });
const [KB, MB, GB] = { fr: ['Ko', 'Mo', 'Go'], ru: ['КБ', 'МБ', 'ГБ'] }[lang() as string] ?? ['KB', 'MB', 'GB'];
export const bytes = (n: number) => (n >= 1e9 ? `${one(n / 1e9)} ${GB}` : n >= 1e6 ? `${one(n / 1e6)} ${MB}` : `${Math.ceil(n / 1e3)} ${KB}`);
/** Para buscar sem se importar com acentos e maiúsculas. */
export const plain = (t: string) => t.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

const RANK: Engine['kind'][] = ['brave', 'chromium', 'edge', 'chrome', 'firefox'];
/** Motor que o perfil vai usar. Mesma regra de `engines::resolve` no núcleo. */
export function engineFor({ engines, missingEngines, settings }: Data, id: string | null): Engine | undefined {
  if (id) return engines.find((e) => e.id === id);
  const here = engines.filter((e) => !missingEngines.includes(e.id));
  return here.find((e) => e.id === settings.defaultEngineId) ?? here.sort((a, b) => RANK.indexOf(a.kind) - RANK.indexOf(b.kind))[0];
}
export const engineName = (e: Engine) => `${e.name} ${e.version.split('.')[0]}`;

/** Só redesenha quando muda algo de `on`, que lista tudo o que `draw` usa. Para listas de centenas de linhas. */
export const Keep = memo(({ draw }: { on: unknown[]; draw: () => React.ReactNode }) => draw(), (a, b) => a.on.every((x, i) => Object.is(x, b.on[i])));
