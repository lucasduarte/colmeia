import { ExternalLink, HeartPulse, Leaf, LoaderCircle, Minus, X } from 'lucide-react';
import type { CSSProperties } from 'react';
import { Avatar } from '../Avatar';
import { EcoButton, EcoTag, type EcoTarget } from '../Eco';
import { plural, t } from '../lang';
import { jpeg, usePhotos, type Open } from '../photos';
import { LocalTag } from '../Local';
import { HiddenTag, HideButton } from '../Hide';
import { SoundButton } from '../Sound';
import { call, useApp } from '../store';
import type { Profile } from '../types';
import { IconButton, Unread } from '../ui';

interface Props {
  open: Open[];
  off: Set<string>;
  onToggle: (id: string) => void;
  onAct: (action: string, ids: string[]) => void;
  onAlive: (ids: string[], on: boolean) => void;
  onEco: (x: EcoTarget) => void;
  roleOf: (id: string) => string;
}

export function Overview({ open, off, onToggle, onAct, onAlive, onEco, roleOf }: Props) {
  const { data, sessions, attempt } = useApp();
  const { images, front } = usePhotos(open);
  const opening = data.profiles.filter((p) => sessions.opening.includes(p.id) && !open.some((o) => o.p.id === p.id));
  const known = new Set(data.groups.map((g) => g.id));
  const groups = [...data.groups.map((g) => ({ id: g.id as string | null, name: g.name })), { id: null, name: t('Sem grupo') }]
    .map((g) => {
      const mine = (p: Profile) => (g.id ? p.groupId === g.id : !p.groupId || !known.has(p.groupId));
      return { ...g, open: open.filter(({ p }) => mine(p)), opening: opening.filter(mine) };
    })
    .filter((g) => g.open.length + g.opening.length > 0);

  return groups.map((g) => {
    const ids = g.open.map(({ p }) => p.id);
    return (
      <section key={g.id ?? '-'} className="shots-group" aria-label={g.name}>
        <div className="row">
          <h2>{g.name}</h2><span className="dim">{plural(ids.length, 'aberto', 'abertos')}</span>
          {ids.length > 1 && <>
            <IconButton label={t('Trazer {group} para a frente', { group: g.name })} onClick={() => onAct('focus', ids)}><ExternalLink size={16} /></IconButton>
            <IconButton label={t('Minimizar {group}', { group: g.name })} disabled={sessions.hidden} onClick={() => onAct('minimize', ids)}><Minus size={16} /></IconButton>
          </>}
        </div>
        <ul className="shots">
          {g.open.map(({ p, s }) => {
            const shown = front[p.id], image = images[shown];
            const role = roleOf(p.id);
            return (
              <li key={p.id} style={{ '--c': p.color } as CSSProperties}>
                <button type="button" className="screen" aria-label={t('Mostrar a janela de {name}', { name: p.name })} onClick={() => onAct('focus', [p.id])}>
                  {image ? <img src={jpeg(image)} alt="" /> : <span className="dim">{image === null ? t('A página não respondeu') : t('Carregando…')}</span>}
                  <LocalTag p={p} />
                  <EcoTag p={p} tabs={s.pages} />
                  <HiddenTag s={s} />
                </button>
                <div className="row">
                  <input type="checkbox" aria-label={t('Incluir {name}', { name: p.name })} checked={!off.has(p.id)} onChange={() => onToggle(p.id)} />
                  <Avatar p={p} />
                  <b className="clip">{p.name}</b><Unread pages={s.pages} /><span className="grow" />
                  {s.headless && <span className="tag">{t('sem janela')}</span>}
                  {role && <span className="tag">{role}</span>}
                  <Alive p={p} onAlive={onAlive} />
                  {!s.headless && <SoundButton p={p} />}
                  <EcoButton p={p} onClick={() => onEco({ profiles: [p] })} />
                  <HideButton p={p} s={s} />
                  <IconButton label={t('Fechar {name}', { name: p.name })} onClick={() => attempt(() => call('close_profiles', { ids: [p.id] }))}><X size={16} /></IconButton>
                </div>
                <ul className="mini-tabs" aria-label={t('Abas de {name}', { name: p.name })}>
                  {s.pages.map((page) => (
                    <li key={page.targetId}><button type="button" className="clip" title={page.url} aria-current={page.targetId === shown || undefined}
                      onClick={() => attempt(() => call('show_page', { id: p.id, target: page.targetId }))}>{page.eco > 0 && <Leaf size={12} className="eco-mark" aria-label={page.resting ? t('Em eco automático, {fps} FPS', { fps: page.eco }) : t('Em eco, {fps} FPS', { fps: page.eco })} />}{page.title || page.url || t('Nova aba')}</button></li>
                  ))}
                </ul>
              </li>
            );
          })}
          {g.opening.map((p) => (
            <li key={p.id} style={{ '--c': p.color } as CSSProperties}>
              <div className="screen"><LoaderCircle className="spin dim" size={22} /></div>
              <div className="row"><Avatar p={p} off /><b className="grow clip">{p.name}</b><span className="dim">{t('Abrindo')}</span></div>
            </li>
          ))}
        </ul>
      </section>
    );
  });
}

export function Alive({ p, onAlive }: { p: Profile; onAlive: Props['onAlive'] }) {
  return (
    <IconButton label={p.keepAlive ? t('Deixar de manter ativas as abas de {name}', { name: p.name }) : t('Manter ativas as abas de {name}, mesmo escondidas', { name: p.name })} aria-pressed={p.keepAlive} onClick={() => onAlive([p.id], !p.keepAlive)}>
      <HeartPulse size={16} />
    </IconButton>
  );
}
