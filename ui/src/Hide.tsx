import { Eye, EyeOff } from 'lucide-react';
import { useState } from 'react';
import { list, t } from './lang';
import type { Open } from './photos';
import { call, useApp } from './store';
import type { Profile } from './types';
import { Button, IconButton } from './ui';

/** Some com as janelas de um perfil da tela e da barra de tarefas, ou as traz de volta. */
export function HideButton({ p, s }: { p: Profile; s: Open['s'] }) {
  const { sessions, attempt } = useApp();
  if (s.headless) return null;
  const inGames = sessions.games.some((g) => g.profileId === p.id);
  return (
    <IconButton label={inGames ? t('{name} está no modo jogos, dentro do app', { name: p.name }) : s.hidden ? t('Trazer {name} de volta', { name: p.name }) : t('Esconder {name}: some da tela e da barra de tarefas', { name: p.name })} aria-pressed={s.hidden} disabled={sessions.hidden || inGames}
      onClick={() => attempt(() => call('hide_profiles', { ids: [p.id], hidden: !s.hidden }))}>
      {s.hidden ? <Eye size={16} /> : <EyeOff size={16} />}
    </IconButton>
  );
}

export const HiddenTag = ({ s }: { s: Open['s'] }) => (s.hidden ? <span className="tag away" title={t('Fora da tela e da barra de tarefas')}><EyeOff size={12} aria-hidden />{t('Escondido')}</span> : null);

/** Lembra quem está escondido: fora do app, nada mais mostra que ele está aberto. */
export function HiddenNote() {
  const { data, sessions, attempt } = useApp();
  const [busy, setBusy] = useState(false);
  const ids = sessions.running.filter((r) => r.hidden).map((r) => r.profileId);
  if (!ids.length || sessions.hidden) return null;
  const names = list(data.profiles.filter((p) => ids.includes(p.id)).map((p) => p.name));
  const back = async () => { setBusy(true); await attempt(() => call('hide_profiles', { ids, hidden: false })); setBusy(false); };
  return <p className="note solo"><EyeOff size={15} aria-hidden /><span className="clip">{ids.length === 1 ? t('Escondido: {names}', { names }) : t('Escondidos: {names}', { names })}</span><Button disabled={busy} onClick={back}>{ids.length === 1 ? t('Trazer de volta') : t('Trazer os {n} de volta', { n: ids.length })}</Button></p>;
}
