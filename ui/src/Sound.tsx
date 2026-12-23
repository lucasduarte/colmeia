import { Headphones, Volume2, VolumeX } from 'lucide-react';
import { t } from './lang';
import type { Open } from './photos';
import { call, useApp } from './store';
import type { Profile } from './types';
import { Button, IconButton } from './ui';

type Tab = Open['s']['pages'][number];

/** Silencia um perfil inteiro ou uma aba. Num perfil fechado, vale para a próxima abertura. */
export function SoundButton({ p, t: tab }: { p: Profile; t?: Tab }) {
  const { sessions, attempt } = useApp();
  // Aberto, vale o que se ouve: o "só este" cala as abas sem mudar a escolha do perfil. Com tudo escondido, o silêncio é de outro motivo.
  const pages = sessions.hidden ? [] : sessions.running.find((r) => r.profileId === p.id)?.pages ?? [];
  const muted = tab ? tab.muted : pages.length ? pages.every((x) => x.muted) : p.mute, { name } = p;
  const label = !tab ? (muted ? t('Devolver o som de {name}', { name }) : t('Silenciar {name}', { name }))
    : tab.title ? (muted ? t('Devolver o som de {tab}, de {name}', { tab: tab.title, name }) : t('Silenciar {tab}, de {name}', { tab: tab.title, name }))
    : muted ? t('Devolver o som de aba, de {name}', { name }) : t('Silenciar aba, de {name}', { name });
  return (
    <IconButton label={label} aria-pressed={muted}
      onClick={() => attempt(() => (tab ? call('mute_tab', { id: p.id, target: tab.targetId, muted: !muted }) : call('mute_profiles', { ids: [p.id], muted: !muted })))}>
      {muted ? <VolumeX size={16} /> : <Volume2 size={16} />}
    </IconButton>
  );
}

/** Deixa só uma aba com som, entre todos os perfis. */
export function SoloButton({ p, t: tab }: { p: Profile; t: Tab }) {
  const { sessions, attempt } = useApp();
  const on = sessions.solo === tab.targetId;
  return <IconButton label={on ? t('Voltar a ouvir os outros') : tab.title ? t('Ouvir só {tab}, de {name}', { tab: tab.title, name: p.name }) : t('Ouvir só esta aba, de {name}', { name: p.name })} aria-pressed={on} onClick={() => attempt(() => call('solo_tab', { target: on ? null : tab.targetId }))}><Headphones size={16} /></IconButton>;
}

/** Lembra por que os outros estão mudos. */
export function SoloNote() {
  const { data, sessions, attempt } = useApp();
  const at = sessions.running.find((r) => r.pages.some((x) => x.targetId === sessions.solo));
  if (!at) return null;
  const tab = at.pages.find((x) => x.targetId === sessions.solo)!.title, name = data.profiles.find((p) => p.id === at.profileId)?.name ?? '';
  return <p className="note solo"><Headphones size={15} aria-hidden /><span className="clip">{tab ? t('Só {tab}, de {name}, está com som.', { tab, name }) : t('Só uma aba, de {name}, está com som.', { name })}</span><Button onClick={() => attempt(() => call('solo_tab', { target: null }))}>{t('Ouvir todos')}</Button></p>;
}
