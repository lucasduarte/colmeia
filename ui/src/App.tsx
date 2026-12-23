import { Archive, Blocks, Bot, ChartColumn, EyeOff, Gamepad2, Globe, LayoutGrid, Network, Search, Settings, Users, X } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { Dialogs } from './Dialogs';
import { plural, t } from './lang';
import { Automation } from './pages/Automation';
import { Backup, saveBackup } from './pages/Backup';
import { Engines } from './pages/Engines';
import { Extensions } from './pages/Extensions';
import { Games } from './pages/Games';
import { Profiles } from './pages/Profiles';
import { Proxies } from './pages/Proxies';
import { SettingsPage } from './pages/Settings';
import { UsagePage } from './pages/Usage';
import { Windows } from './pages/Windows';
import { Palette, type Command } from './Palette';
import { call, useApp } from './store';
import { Button, IconButton, useFront } from './ui';

/** `start` pede que a página já abra numa tarefa, como criar um perfil. */
const PAGES = {
  profiles: [t('Perfis'), Users, Profiles],
  windows: [t('Janelas'), LayoutGrid, Windows],
  games: [t('Jogos'), Gamepad2, Games],
  proxies: [t('Proxies'), Network, Proxies],
  extensions: [t('Extensões'), Blocks, Extensions],
  automation: [t('Automação'), Bot, Automation],
  usage: [t('Consumo'), ChartColumn, UsagePage],
  engines: [t('Motores'), Globe, Engines],
  backup: [t('Backup'), Archive, Backup],
  settings: [t('API e ajustes'), Settings, SettingsPage],
} as const satisfies Record<string, readonly [string, typeof Users, React.ComponentType<{ start?: string }>]>;
type PageId = keyof typeof PAGES;
const ORDER = Object.keys(PAGES) as PageId[];
// Trocar de língua recarrega a tela, e a pessoa continua na página em que estava.
const FIRST = ORDER.find((id) => id === sessionStorage.getItem('pagina')) ?? 'profiles';

export function App() {
  const [place, setPlace] = useState<{ page: PageId; start?: string; n: number }>({ page: FIRST, n: 0 });
  const [searching, setSearching] = useState(false);
  const { data, sessions, recording, toasts, dismiss, attempt, notify, open } = useApp();
  const front = useFront();
  const go = (page: PageId, start?: string) => setPlace((p) => ({ page, start, n: p.n + 1 }));
  useEffect(() => sessionStorage.setItem('pagina', place.page), [place.page]);

  const commands = useMemo<Command[]>(() => {
    const live = sessions.running.map((r) => r.profileId);
    return [
      { label: t('Novo perfil'), hint: 'Ctrl+N', run: () => go('profiles', 'new') },
      { label: t('Criar perfis por planilha'), hint: t('Ação'), run: () => go('profiles', 'import') },
      { label: t('Gravar roteiro'), hint: t('Ação'), run: () => go('automation', 'record') },
      ...data.scripts.map((s) => ({ label: t('Executar {name}', { name: s.name }), hint: t('Roteiro'), run: () => go('automation', `run:${s.id}`) })),
      ...data.kits.map((k) => ({ label: t('Abrir o conjunto {name}', { name: k.name }), hint: t('Conjunto'), run: () => open([], { kit: k.id }) })),
      { label: t('Fazer backup agora'), hint: t('Ação'), run: () => attempt(async () => notify(true, await saveBackup(null, null))) },
      ...(live.length ? [
        { label: t('Ver tudo o que está aberto, lado a lado'), hint: t('Ação'), run: () => go('windows', 'wall') },
        { label: t('Fechar todos os perfis abertos'), hint: t('Ação'), run: () => attempt(() => call('close_everything')) },
        { label: t('Organizar janelas em grade'), hint: t('Ação'), run: () => attempt(() => call('arrange', { ids: live, options: { mode: 'grid', monitors: [], columns: 0, gap: data.settings.windowGap } })) },
        { label: t('Esconder tudo'), hint: data.settings.hotkeys.hide || t('Ação'), run: () => attempt(() => call('hide_all', { hidden: true })) },
        { label: t('Silenciar todos os perfis abertos'), hint: t('Ação'), run: () => attempt(() => call('mute_profiles', { ids: live, muted: true })) },
        { label: t('Devolver o som de todos'), hint: t('Ação'), run: () => attempt(() => call('mute_profiles', { ids: live, muted: false })) },
        ...(sessions.hidden ? [] : [{ label: t('Minimizar todas as janelas'), hint: t('Ação'), run: () => attempt(() => call('windows_action', { ids: live, action: 'minimize' })) }]),
      ] : []),
      ...ORDER.map((id, i) => ({ label: PAGES[id][0], hint: t('Página · Ctrl+{key}', { key: (i + 1) % 10 }), run: () => go(id) })),
    ];
  }, [data, sessions, attempt, open]);

  useEffect(() => {
    const press = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const key = e.key.toLowerCase();
      // Com um diálogo aberto, trocar de página perderia o que a pessoa está preenchendo.
      if (document.querySelector('dialog[open]:not(.palette)')) return;
      const page = /^\d$/.test(key) ? ORDER[(Number(key) || 10) - 1] : undefined;
      if (key === 'k') setSearching((s) => !s);
      else if (key === 'n') { setSearching(false); go('profiles', 'new'); }
      else if (page) { setSearching(false); go(page); }
      else return;
      e.preventDefault();
    };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, []);

  useEffect(() => {
    const writing = (e: Event) => e.target instanceof Element && e.target.matches('textarea, input:not([type=checkbox], [type=radio], [type=color])');
    // Um arquivo ou um link solto na janela trocaria o app pela página dele. Texto num campo continua valendo.
    const drag = (e: DragEvent) => {
      if (e.defaultPrevented || (writing(e) && !e.dataTransfer?.types.includes('Files'))) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'none';
    };
    // O menu da página tem Recarregar, que jogaria fora o que está sendo editado.
    const menu = (e: MouseEvent) => { if (!writing(e) && !getSelection()?.toString()) e.preventDefault(); };
    window.addEventListener('dragover', drag);
    window.addEventListener('drop', drag);
    window.addEventListener('contextmenu', menu);
    return () => { window.removeEventListener('dragover', drag); window.removeEventListener('drop', drag); window.removeEventListener('contextmenu', menu); };
  }, []);

  const Page: React.ComponentType<{ start?: string }> = PAGES[place.page][2];
  return (
    <div className="shell">
      <nav aria-label={t('Principal')}>
        <div className="brand">
          <svg viewBox="0 0 24 24" width="26" aria-hidden><path d="M12 1 21.5 6.5v11L12 23 2.5 17.5v-11z" fill="var(--accent)" /><path d="m12 5.6 2.8 1.6v3.3L12 12.1l-2.8-1.6V7.2zM8.9 11.1l2.8 1.6V16l-2.8 1.6L6 16v-3.3zm6.2 0 2.9 1.6V16l-2.9 1.6-2.8-1.6v-3.3z" fill="var(--accent-ink)" /></svg>
          Colmeia
        </div>
        <button type="button" className="find" aria-keyshortcuts="Control+K" onClick={() => setSearching(true)}><Search size={15} aria-hidden />{t('Buscar')}<kbd>Ctrl K</kbd></button>
        {ORDER.map((id) => {
          const [label, Icon] = PAGES[id];
          return (
            <button key={id} type="button" aria-current={place.page === id ? 'page' : undefined} onClick={() => go(id)}>
              <Icon size={17} aria-hidden />{label}
              {id === 'windows' && sessions.running.length > 0 && <span className="count" aria-label={plural(sessions.running.length, 'abertas', 'abertas')}>{sessions.running.length}</span>}
              {id === 'automation' && recording?.live && <span className="rec" aria-label={t('gravando')} />}
            </button>
          );
        })}
      </nav>
      <main key={place.n}>
        {sessions.hidden && sessions.running.length > 0 && <p className="alert calm row"><EyeOff size={16} aria-hidden /><span className="grow">{t('As janelas dos perfis estão escondidas e sem som.')}</span><Button onClick={() => attempt(() => call('hide_all', { hidden: false }))}>{t('Mostrar tudo')}</Button></p>}
        <Page start={place.start} />
      </main>
      <Dialogs />
      {searching && <Palette commands={commands} onClose={() => setSearching(false)} />}
      {createPortal(<div className="toasts" role="status">
        {toasts.map((toast) => (
          <div key={toast.id} className={toast.ok ? 'toast' : 'toast bad'}><p>{toast.text}</p><IconButton label={t('Dispensar')} onClick={() => dismiss(toast.id)}><X size={15} /></IconButton></div>
        ))}
      </div>, front)}
    </div>
  );
}
