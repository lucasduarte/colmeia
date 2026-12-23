import { Circle, Square, Trash2, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { plural, t } from '../lang';
import { summary } from '../steps';
import { call, useApp } from '../store';
import type { Recording, Step } from '../types';
import { Button, Confirm, Dialog, Field, IconButton } from '../ui';

export function StartRecording({ onClose }: { onClose: () => void }) {
  const { data, sessions, attempt, open } = useApp();
  const list = data.profiles.filter((p) => !p.deletedAt);
  const running = new Set(sessions.running.filter((r) => !r.headless).map((r) => r.profileId));
  const [id, setId] = useState(() => (list.find((p) => running.has(p.id)) ?? list[0])?.id ?? '');
  const [busy, setBusy] = useState(false);
  // Fechar o diálogo enquanto o perfil abre é desistir de gravar.
  const gone = useRef(false);
  useEffect(() => { gone.current = false; return () => { gone.current = true; }; }, []);
  const start = async () => {
    setBusy(true);
    if (!running.has(id)) await open([id]);
    // Quem não abriu já mostrou o motivo, ou está perguntando a senha ou o país.
    const opened = running.has(id) || (await call<{ running: { profileId: string }[] }>('sessions')).running.some((r) => r.profileId === id);
    if (gone.current) return;
    if (opened) await attempt(() => call('start_recording', { id }));
    setBusy(false);
    if (!gone.current) onClose();
  };
  return (
    <Dialog title={t('Gravar roteiro')} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" icon={<Circle size={13} fill="currentColor" />} disabled={!id || busy} onClick={start}>{busy ? t('Abrindo') : t('Começar a gravar')}</Button></>}>
      <Field label={t('Perfil')}><select value={id} onChange={(e) => setId(e.target.value)}>{list.map((p) => <option key={p.id} value={p.id}>{running.has(p.id) ? t('{name} (aberto)', { name: p.name }) : p.name}</option>)}</select></Field>
      <p className="note">{t('Use o navegador normalmente: cliques, digitação, teclas, rolagem e páginas viram passos, que você confere antes de salvar. Senhas não são gravadas; no lugar delas entra a senha da aba Conta do perfil.')}</p>
    </Dialog>
  );
}

/** Passos chegando ao vivo, enquanto a pessoa usa o navegador. */
export function LiveRecording({ recording: r, onDone }: { recording: Recording; onDone: (steps: Step[]) => void }) {
  const { data, attempt } = useApp();
  const [dropping, setDropping] = useState(false);
  const end = useRef<HTMLOListElement>(null);
  useEffect(() => { end.current?.scrollTo({ top: end.current.scrollHeight }); }, [r.steps.length]);
  const stop = (keep: boolean) => attempt(async () => { const done = await call<Recording | null>('stop_recording'); if (keep && done) onDone(done.steps); });
  const name = data.profiles.find((p) => p.id === r.profileId)?.name ?? '';
  return (
    <section className="card" aria-label={t('Gravação')}>
      <div className="row"><h2 className="grow">{r.live ? <>{t('Gravando em {name}', { name })} <span className="rec inline-rec" /></> : t('A janela de {name} fechou; a gravação está guardada', { name })}</h2>
        <Button kind="ghost" icon={<Trash2 size={15} />} onClick={() => (r.steps.length ? setDropping(true) : stop(false))}>{t('Descartar')}</Button>
        <Button kind="primary" icon={<Square size={13} />} disabled={!r.steps.length} onClick={() => stop(true)}>{t('Parar e revisar')}</Button>
      </div>
      {r.steps.length === 0 ? <p className="dim">{t('Os passos aparecem aqui conforme você usa o navegador.')}</p> : (
        <ol className="recorded" ref={end}>{r.steps.map((s, i) => { const [what, detail] = summary(s); return <li key={i}><b>{what}</b><span className="grow clip dim" title={detail}>{detail}</span><IconButton label={t('Tirar o passo {place}', { place: i + 1 })} onClick={() => attempt(() => call('remove_recorded', { index: i }))}><X size={14} /></IconButton></li>; })}</ol>
      )}
      {r.notes.map((n) => <p key={n} className="alert">{n}</p>)}
      {dropping && <Confirm title={t('Descartar a gravação?')} action={t('Descartar')} onClose={() => setDropping(false)} onConfirm={() => stop(false)}><p>{plural(r.steps.length, 'Os {n} passos gravados se perdem.', 'Os {n} passos gravados se perdem.')}</p></Confirm>}
    </section>
  );
}
