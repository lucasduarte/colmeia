import { Leaf } from 'lucide-react';
import { useState } from 'react';
import { gap, plural, t } from './lang';
import { rich } from './rich';
import type { Open } from './photos';
import { call, useApp } from './store';
import type { Profile } from './types';
import { Button, Dialog, IconButton, Toggle } from './ui';

type Tab = Open['s']['pages'][number];

/** Limite escolhido: o da aba passa na frente do que é do perfil. 0 é sem eco. */
export const ecoOf = (p: Profile, tab?: Tab) => tab?.ownEco ?? (p.eco ? p.ecoFps : 0);

/** Aparece onde o eco está valendo. Num perfil, conta as abas quando só algumas estão nele. */
export function EcoTag({ p, t: tab, tabs = [] }: { p: Profile; t?: Tab; tabs?: Tab[] }) {
  const seen = tab ? [tab] : tabs, auto = seen.length > 0 && seen.every((x) => x.resting);
  const fps = auto || tab ? seen[0].eco : ecoOf(p), some = fps ? 0 : seen.filter((x) => x.eco).length;
  if (!fps && !some) return null;
  const title = auto ? t('Eco automático: {fps} quadros por segundo enquanto não está na frente', { fps }) : fps ? t('Modo eco: no máximo {fps} quadros por segundo', { fps }) : t('Abas em modo eco');
  return <span className="tag eco" title={title}><Leaf size={12} aria-hidden />{!fps ? plural(some, 'aba em eco', 'abas em eco') : auto ? t('Eco auto {fps} FPS', { fps }) : t('Eco {fps} FPS', { fps })}</span>;
}

/** Limita sozinho quem sai da frente. Vale para todos os perfis. */
export function AutoEco() {
  const { data, change } = useApp();
  const { autoEco, autoEcoFps } = data.settings;
  const [fps, setFps] = useState(autoEcoFps);
  const save = () => { if (fps && fps !== autoEcoFps) change({ autoEcoFps: fps }); else setFps(autoEcoFps); };
  return (
    <>
      <Toggle label={t('Eco automático em todos os perfis')} hint={`${t('O navegador que não está na frente desenha poucos quadros por segundo e volta ao normal assim que você clica nele. Não mexe nas abas mantidas ativas, em quem está num roteiro ou no sincronizador, nem na aba que você deixou sem eco.')}${gap()}${LIMITS}`} checked={autoEco} onChange={(v) => change({ autoEco: v })} />
      {autoEco && <span className="inline">{rich('Fora da frente, no máximo {fps} FPS', { fps: <input type="number" min={1} max={240} aria-label={t('Quadros por segundo fora da frente')} value={fps || ''} onChange={(e) => setFps(Math.min(240, Math.max(0, Math.round(+e.target.value))))} onBlur={save} onKeyDown={(e) => { if (e.key === 'Enter') save(); }} /> })}</span>}
    </>
  );
}

export function EcoButton({ p, t: tab, onClick }: { p: Profile; t?: Tab; onClick: () => void }) {
  const fps = ecoOf(p, tab), { name } = p;
  const label = !tab ? (fps ? t('Modo eco de {name}: {fps} FPS', { name, fps }) : t('Modo eco de {name}', { name }))
    : tab.title ? (fps ? t('Modo eco de {tab}, de {name}: {fps} FPS', { tab: tab.title, name, fps }) : t('Modo eco de {tab}, de {name}', { tab: tab.title, name }))
    : fps ? t('Modo eco de aba, de {name}: {fps} FPS', { name, fps }) : t('Modo eco de aba, de {name}', { name });
  return <IconButton label={label} aria-pressed={fps > 0} onClick={onClick}><Leaf size={16} /></IconButton>;
}

const COMMON = [5, 10, 15, 24, 30, 60];
const CHOICES = { off: t('Sem eco'), on: t('Em eco') } as const;

export interface EcoTarget { profiles: Profile[]; tab?: Tab }

/** Liga o eco e escolhe o limite, nos perfis indicados ou numa aba só. Vale na hora. */
export function EcoDialog({ profiles, tab, onClose }: EcoTarget & { onClose: () => void }) {
  const { attempt } = useApp();
  const [first] = profiles;
  const [mode, setMode] = useState<'follow' | keyof typeof CHOICES>(tab ? (tab.ownEco === null ? 'follow' : tab.ownEco ? 'on' : 'off') : 'on');
  const [fps, setFps] = useState(ecoOf(first, tab) || first.ecoFps);
  const save = async () => {
    const limit = Math.min(240, Math.max(1, Math.round(fps) || 1));
    const ok = await attempt(() => (tab
      ? call('eco_tab', { id: first.id, target: tab.targetId, limit: mode === 'follow' ? null : mode === 'on' ? limit : 0 })
      : call('patch_profiles', { ids: profiles.map((p) => p.id), patch: mode === 'on' ? { eco: true, ecoFps: limit } : { eco: false } })));
    if (ok) onClose();
  };
  const page = tab && (tab.title || tab.url);
  const title = page ? t('Modo eco: {tab}', { tab: page }) : tab ? t('Modo eco: Nova aba') : profiles.length > 1 ? plural(profiles.length, 'Modo eco em {n} perfil', 'Modo eco em {n} perfis') : t('Modo eco de {name}', { name: first.name });
  return (
    <Dialog title={title} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" onClick={save}>{t('Aplicar')}</Button></>}>
      <div className="segmented" role="radiogroup" aria-label={t('Modo eco')}>{(tab ? ['follow', 'on', 'off'] as const : ['on', 'off'] as const).map((m) => <button key={m} type="button" role="radio" aria-checked={mode === m} onClick={() => setMode(m)}>{m !== 'follow' ? CHOICES[m] : first.eco ? t('Seguir o perfil ({fps} FPS)', { fps: first.ecoFps }) : t('Seguir o perfil (sem eco)')}</button>)}</div>
      {mode === 'on' && <EcoFps value={fps} onChange={setFps} />}
      <p className="note">{tab ? t('Vale enquanto esta aba estiver aberta.') : t('Vale para todas as abas do perfil, abertas e novas, e fica salvo. O Windows também passa a rodar o navegador nos núcleos econômicos.')}{gap()}{t('Uma página que não obedecer na hora obedece depois de recarregada.')}{gap()}{LIMITS}</p>
      {!tab && <><hr /><AutoEco /></>}
    </Dialog>
  );
}

export const LIMITS = t('Vídeos e animações simples seguem no ritmo deles.');

export function EcoFps({ value, onChange }: { value: number; onChange: (fps: number) => void }) {
  return (
    <div className="row wrap-row">
      <div className="chips">{COMMON.map((n) => <button key={n} type="button" className="chip big" aria-pressed={value === n} onClick={() => onChange(n)}>{n}</button>)}</div>
      <span className="inline">{rich('No máximo {fps} FPS', { fps: <input type="number" min={1} max={240} aria-label={t('Quadros por segundo')} value={value || ''} onChange={(e) => onChange(Math.min(240, Math.max(0, Math.round(+e.target.value))))} /> })}</span>
    </div>
  );
}
