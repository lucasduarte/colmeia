import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { capital, lang, plural, t } from './lang';
import { answered, ask, keptToasts, progress, settle, swaps, type Grid, type Link, type OpenOptions, type Question, type Toast } from './pending';
import type { Data, Extension, Outcome, Recording, Run, Sessions, Settings } from './types';
import { useFront } from './ui';

export const call = <T = void,>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args);

export type Patch = { [K in keyof Settings]?: Settings[K] extends unknown[] ? Settings[K] : Settings[K] extends object ? Partial<Settings[K]> : Settings[K] };

interface Ctx {
  data: Data;
  sessions: Sessions;
  /** Abas do modo jogos, na ordem da tela. */
  games: string[];
  setGames: React.Dispatch<React.SetStateAction<string[]>>;
  runs: Run[];
  recording: Recording | null;
  downloads: Record<string, number>;
  backup: { done: number; total: number } | null;
  toasts: Toast[];
  notify: (ok: boolean, text: string, how?: { stay?: boolean }) => void;
  dismiss: (id: number) => void;
  /** Executa, mostra o erro se falhar e devolve se deu certo. */
  attempt: (work: () => Promise<unknown>, success?: string) => Promise<boolean>;
  /** Muda só estes ajustes; os outros podem ter mudado no núcleo enquanto isso. */
  change: (patch: Patch, success?: string) => Promise<boolean>;
  /** Abre perfis, resume as falhas e separa os que dependem de uma resposta. */
  open: (ids: string[], options?: OpenOptions) => Promise<void>;
  /** O que falta responder para abrir perfis, na ordem de chegada. */
  questions: Question[];
  /** Responde por estes perfis. Sem resposta, eles ficam fechados. */
  answer: (q: Question, ids: string[], reply: OpenOptions | null) => void;
  /** Abre um link que veio de outro programa. */
  openLink: (link: Link, options?: OpenOptions) => Promise<void>;
  /** Links que já têm perfil escolhido e ainda estão abrindo. */
  sent: string[];
  /** A extensão sendo instalada e a que espera a escolha dos perfis: continuam se a pessoa sair da página delas. */
  installing: string;
  setInstalling: (id: string) => void;
  choosing: Extension | null;
  setChoosing: (e: Extension | null) => void;
}

const Context = createContext<Ctx | null>(null);
export const useApp = () => useContext(Context)!;

const SESSION_KINDS = ['sessions', 'sync', 'hidden'];
const OTHERS = ['runs', 'recording'];
const KEPT = keptToasts(sessionStorage);

export function AppProvider({ children }: { children: ReactNode }) {
  const [data, setData] = useState<Data | null>(null);
  const [failure, setFailure] = useState('');
  const [sessions, setSessions] = useState<Sessions>({ running: [], opening: [], closing: [], sync: null, alivePaused: null, links: [], games: [], solo: null, hidden: false, tray: false });
  const [games, setGames] = useState<string[]>(() => JSON.parse(sessionStorage.getItem('jogos') ?? '[]'));
  const [runs, setRuns] = useState<Run[]>([]);
  const [recording, setRecording] = useState<Recording | null>(null);
  const [downloads, setDownloads] = useState<Record<string, number>>({});
  const [backup, setBackup] = useState<Ctx['backup']>(null);
  const [toasts, setToasts] = useState(KEPT);
  const [installing, setInstalling] = useState('');
  const [choosing, setChoosing] = useState<Extension | null>(null);
  const nextToast = useRef(KEPT.length + 1);

  const dismiss = useCallback((id: number) => setToasts((t) => t.filter((x) => x.id !== id)), []);
  const notify = useCallback((ok: boolean, said: string, { stay = false, answer = false } = {}) => {
    const id = nextToast.current++, text = ok ? said : capital(said);
    // Um aviso de sucesso substitui o anterior; erros se acumulam até serem lidos.
    setToasts((t) => [...t.filter((x) => (!x.ok || x.stay) && x.text !== text).slice(-3), { id, ok, text, stay, answer }]);
    // Erros ficam até serem fechados; o usuário pode estar olhando para outra janela.
    if (ok && !stay) setTimeout(() => dismiss(id), 5000);
  }, [dismiss]);

  const attempt = useCallback(async (work: () => Promise<unknown>, success?: string) => {
    // Quem tenta de novo já leu os erros que estavam na tela.
    const read = nextToast.current;
    const clear = () => setToasts((t) => t.filter((x) => !x.answer || x.id >= read));
    try {
      await work();
      clear();
      if (success) notify(true, success);
      return true;
    } catch (e) {
      clear();
      notify(false, String(e), { answer: true });
      return false;
    }
  }, [notify]);

  const change = useCallback((patch: Patch, success?: string) => attempt(() => call('save_settings', { patch }), success), [attempt]);

  const [questions, setQuestions] = useState<Question[]>([]);
  const nextQuestion = useRef(1);
  const enqueue = useCallback((q: Omit<Question, 'key'>) => { const key = nextQuestion.current++; setQuestions((all) => ask(all, { ...q, key })); }, []);

  // A grade só é refeita depois da última resposta: antes, as janelas tomariam o foco de quem digita uma senha.
  const regrid = useCallback(async (grid: Grid | undefined, ids: string[], opened: string[]) => {
    if (grid && settle(grid, ids, opened)) await call('arrange', { ids: grid.ids, options: grid.arrange });
  }, []);

  const [asking, setAsking] = useState(0);
  const open = useCallback(async (ids: string[], { arrange, ...options }: OpenOptions = {}, before?: Grid) => {
    setAsking((n) => n + 1);
    await attempt(async () => {
      const all = await call<Outcome[]>('open_profiles', { ids, arrange: arrange ?? null, acceptCountry: false, headless: false, light: false, password: null, kit: null, ...options })
        .catch(async (e) => { await regrid(before, ids, []); throw e; });
      const [waiting, done] = [all.filter((o) => o.countryChanged || o.locked), all.filter((o) => !o.countryChanged && !o.locked)];
      const grid = before ?? (arrange && waiting.length ? { ids, arrange, waiting: new Set(waiting.map((o) => o.profileId)), late: false } : undefined);
      for (const kind of ['country', 'password'] as const) {
        const theirs = waiting.filter((o) => o.locked === (kind === 'password')).map((o) => o.profileId);
        if (theirs.length) enqueue({ kind, ids: theirs, options, grid });
      }
      if (before) await regrid(before, done.map((o) => o.profileId), done.filter((o) => o.ok).map((o) => o.profileId));
      const failed = done.filter((o) => !o.ok && !o.gaveUp);
      if (failed.length === 1) throw failed[0].error;
      if (failed.length > 1) {
        const reasons = [...new Set(failed.map((f) => f.error))];
        throw plural(failed.length, '{n} perfil não abriu. {reasons}', '{n} perfis não abriram. {reasons}', { reasons: `${reasons.slice(0, 3).join(' · ')}${reasons.length > 3 ? ' …' : ''}` });
      }
    });
    setAsking((n) => n - 1);
  }, [attempt, regrid, enqueue]);

  const [sent, setSent] = useState<string[]>([]);
  const openLink = useCallback(async (link: Link, options: OpenOptions = {}) => {
    setSent((s) => [...s, link.url]);
    await attempt(async () => {
      const o = await call<Outcome>('open_link', { ...link, acceptCountry: options.acceptCountry ?? false, password: options.password ?? null });
      if (o.countryChanged || o.locked) enqueue({ kind: o.locked ? 'password' : 'country', ids: [link.id], options, link });
      else if (!o.ok && !o.gaveUp) throw o.error;
    });
    // Se não abriu, o núcleo o devolveu à lista: com ela em dia, a escolha do perfil volta à tela, e não um instante antes.
    await call<Sessions>('sessions').then(setSessions, () => {});
    setSent((s) => s.filter((u) => u !== link.url));
  }, [attempt, enqueue]);

  const answer = useCallback((q: Question, ids: string[], reply: OpenOptions | null) => {
    setQuestions((all) => answered(all, q.key, ids));
    if (!reply) regrid(q.grid, ids, []).catch((e) => notify(false, String(e)));
    else if (q.link) openLink(q.link, { ...q.options, ...reply });
    else open(ids, { ...q.options, ...reply }, q.grid);
  }, [notify, open, openLink, regrid]);

  useEffect(() => {
    // Uma rajada de eventos vira uma única recarga de cada tipo.
    const timers: Record<string, ReturnType<typeof setTimeout>> = {};
    const soon = (key: string, fn: () => void, ms = 60) => { timers[key] ??= setTimeout(() => { delete timers[key]; fn(); }, ms); };
    const loadData = () => call<Data>('load').then(setData, (e) => setFailure(String(e)));
    const loadSessions = () => call<Sessions>('sessions').then(setSessions);
    const loadRuns = () => call<Run[]>('runs').then(setRuns);
    const loadRecording = () => call<Recording | null>('recording').then(setRecording);
    loadData(); loadSessions(); loadRuns(); loadRecording();
    // A lista do modo jogos vive só nesta tela: se ela recarregou, as janelas que ficaram por cima do app voltam a ser dos perfis.
    call('show_games', { tiles: [], shown: false, here: false }).catch(() => {});
    const off = listen<{ kind: string; payload: any }>('colmeia', ({ payload: { kind, payload } }) => {
      if (kind === 'all' && payload.lost) setDownloads({});
      if (kind === 'download') {
        setDownloads((d) => progress(d, payload));
      } else if (kind === 'backup') {
        setBackup(payload.done < payload.total ? payload : null);
      } else if (kind === 'notice') {
        notify(payload.ok, payload.text);
      } else if (kind === 'reminder') {
        notify(true, payload.text ? t('Lembrete de {name}: {text}', { name: payload.name, text: payload.text }) : t('Lembrete de {name}', { name: payload.name }), { stay: true });
      } else {
        if (kind === 'all' || SESSION_KINDS.includes(kind)) soon('sessions', loadSessions);
        if (kind === 'all' || kind === 'runs') soon('runs', loadRuns, 250);
        if (kind === 'all' || kind === 'recording') soon('recording', loadRecording);
        if (kind === 'all' || ![...SESSION_KINDS, ...OTHERS].includes(kind)) soon('data', loadData);
      }
    });
    return () => { off.then((f) => f()); Object.values(timers).forEach(clearTimeout); };
  }, [notify]);

  // A troca de língua recarrega a tela, e a grade volta com os mesmos jogos.
  useEffect(() => sessionStorage.setItem('jogos', JSON.stringify(games)), [games]);

  // Os textos das constantes foram escolhidos quando os módulos carregaram: só recarregando a tela eles trocam de língua. Com um
  // diálogo aberto, ela espera: ele pode ter algo ainda não salvo, ou ser o da restauração que trouxe a língua e ainda vai dizer
  // como ficou. A pausa é para os avisos que chegam logo atrás.
  const clear = useFront() === document.body, wanted = data?.settings.language ?? lang();
  useEffect(() => {
    if (!clear || asking || sent.length || wanted === lang()) return;
    const timer = setTimeout(() => { if (swaps(sessionStorage, lang(), wanted, toasts)) location.reload(); }, 200);
    return () => clearTimeout(timer);
  }, [clear, asking, sent, wanted, toasts]);

  const value = useMemo(
    () => data && { data, sessions, games, setGames, runs, recording, downloads, backup, toasts, notify, dismiss, attempt, change, open, questions, answer, openLink, sent, installing, setInstalling, choosing, setChoosing },
    [data, sessions, games, runs, recording, downloads, backup, toasts, notify, dismiss, attempt, change, open, questions, answer, openLink, sent, installing, choosing],
  );
  if (failure) return <p className="fatal">{t('Não foi possível abrir os dados da Colmeia. {error}', { error: failure })}</p>;
  return value && <Context.Provider value={value}>{children}</Context.Provider>;
}
