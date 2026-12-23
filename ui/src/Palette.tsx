import { useMemo, useState } from 'react';
import { t } from './lang';
import { call, useApp } from './store';
import { plain, useModal } from './ui';

export interface Command { label: string; hint: string; run: () => unknown }

/** Busca rápida (Ctrl+K): perfis, roteiros, páginas e ações. */
export function Palette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const { data, sessions, open, attempt } = useApp();
  const [query, setQuery] = useState('');
  const [at, setAt] = useState(0);
  const ref = useModal(onClose);

  const everything = useMemo<Command[]>(() => {
    const running = new Set(sessions.running.map((r) => r.profileId));
    const profiles = data.profiles.filter((p) => !p.deletedAt).sort((a, b) => Number(b.favorite) - Number(a.favorite));
    return [
      ...profiles.map((p) => (running.has(p.id)
        ? { label: p.name, hint: t('Mostrar janela'), run: () => attempt(() => call('windows_action', { ids: [p.id], action: 'focus' })) }
        : { label: p.name, hint: t('Abrir perfil'), run: () => open([p.id]) })),
      ...profiles.filter((p) => running.has(p.id)).map((p) => ({ label: t('Fechar {name}', { name: p.name }), hint: t('Perfil aberto'), run: () => attempt(() => call('close_profiles', { ids: [p.id] })) })),
      ...(sessions.hidden ? [] : sessions.running.filter((r) => !r.headless && !r.hidden)).flatMap((r) => { const p = profiles.find((x) => x.id === r.profileId); return p ? [{ label: t('Esconder {name}', { name: p.name }), hint: t('Perfil aberto'), run: () => attempt(() => call('hide_profiles', { ids: [p.id], hidden: true })) }] : []; }),
      ...data.groups.map((g) => ({ label: t('Abrir o grupo {name}', { name: g.name }), hint: t('Grupo'), run: () => open(profiles.filter((p) => p.groupId === g.id).map((p) => p.id)) })),
      ...commands,
    ];
  }, [data, sessions, commands, open, attempt]);

  const words = plain(query).split(/\s+/).filter(Boolean);
  const found = everything.filter((c) => { const t = plain(`${c.label} ${c.hint}`); return words.every((w) => t.includes(w)); }).slice(0, 40);
  const current = Math.min(at, found.length - 1);
  const run = (c?: Command) => { if (c) { onClose(); c.run(); } };
  const move = (to: number) => {
    setAt(to);
    ref.current?.querySelectorAll('[role=option]')[to]?.scrollIntoView({ block: 'nearest' });
  };
  return (
    <dialog ref={ref} className="palette" aria-label={t('Busca rápida')} onCancel={(e) => { e.preventDefault(); onClose(); }} onClick={(e) => { if (e.target === ref.current) onClose(); }}>
      <input autoFocus role="combobox" aria-expanded aria-controls="paleta" aria-activedescendant={found.length ? `paleta-${current}` : undefined} aria-label={t('Buscar perfil, página ou ação')} placeholder={t('Buscar perfil, página ou ação')}
        value={query} onChange={(e) => { setQuery(e.target.value); setAt(0); }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') { e.preventDefault(); move(Math.min(current + 1, found.length - 1)); }
          else if (e.key === 'ArrowUp') { e.preventDefault(); move(Math.max(current - 1, 0)); }
          else if (e.key === 'Enter') { e.preventDefault(); run(found[current]); }
        }} />
      <ul id="paleta" role="listbox" aria-label={t('Resultados')}>
        {found.map((c, i) => <li key={`${c.hint}${c.label}${i}`} id={`paleta-${i}`} role="option" aria-selected={i === current} onMouseMove={() => { if (i !== current) setAt(i); }} onClick={() => run(c)}><span className="grow clip">{c.label}</span><span className="dim">{c.hint}</span></li>)}
        {!found.length && <li className="dim">{t('Nada com esse nome')}</li>}
      </ul>
    </dialog>
  );
}
