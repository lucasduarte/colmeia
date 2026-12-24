import { useMemo, useState, useId, type CSSProperties, type KeyboardEvent } from 'react';
import { t } from './lang';
import { useApp } from './store';

const FIRST_COLOR = '#e0a526';
const COLORS = [
  '#e5484d', '#c2476b', '#d6409f', '#f09ab5', '#b98ae6', '#8a5bc7', '#6a4bd8', '#2b4a9b', '#4a74d1', '#3b9eff', '#5bc4cf', '#2f95a8',
  '#1f7a6d', '#3cc38a', '#4b9b5a', '#2f6b3f', '#9bbf3b', '#f2d04c', FIRST_COLOR, '#f07c28', '#d9633b', '#8d6242', '#7b8794', '#4d5762',
];

/** Aceita `#abc`, `abc`, `#aabbcc` e `aabbcc`. */
const hex = (text: string) => {
  const x = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text.trim())?.[1].toLowerCase();
  return x && `#${x.length === 3 ? [...x].map((c) => c + c).join('') : x}`;
};

/** Cores prontas, as que outros perfis já usam e o seletor com qualquer cor. Com `auto`, também a escolha do app, que é a cor vazia. */
export function ColorField({ value, auto, onChange }: { value: string; auto?: string; onChange: (color: string) => void }) {
  const { data } = useApp();
  const name = useId();
  const [draft, setDraft] = useState<string | null>(null);
  const used = useMemo(() => [...new Set(data.profiles.map((p) => p.color.toLowerCase()))].filter((c) => hex(c) && !COLORS.includes(c)).slice(0, 12), [data.profiles]);
  const own = !!value && ![...COLORS, ...used].includes(value.toLowerCase());
  const pick = (c: string) => { setDraft(null); onChange(c); };
  // O Enter confirma a cor, sem enviar o formulário em volta.
  const hold = (e: KeyboardEvent) => { if (e.key === 'Enter') { e.preventDefault(); setDraft(null); } };
  return (
    <fieldset className="field"><legend>{t('Cor')}</legend>
      {auto && <label className="check"><input type="radio" name={name} checked={!value} onChange={() => pick('')} /> {auto}</label>}
      <div className="swatches" onKeyDown={hold}>{[...COLORS, ...used].map((c) => <label key={c} title={c} style={{ '--c': c } as CSSProperties}><input type="radio" name={name} aria-label={c} checked={value.toLowerCase() === c} onChange={() => pick(c)} /></label>)}</div>
      <div className="row">
        <label className="btn any-color"><i className={own ? 'hex on' : 'hex on rainbow'} style={own ? { '--c': value } as CSSProperties : undefined} />{t('Outra cor')}<input type="color" aria-label={t('Escolher qualquer cor')} value={hex(value) ?? FIRST_COLOR} onChange={(e) => pick(e.target.value)} /></label>
        <input className="color-code" aria-label={t('Código da cor')} spellCheck={false} maxLength={7} value={draft ?? value} onKeyDown={hold} onBlur={() => setDraft(null)} onChange={(e) => { const c = hex(e.target.value); setDraft(e.target.value); if (c) onChange(c); }} />
      </div>
    </fieldset>
  );
}
