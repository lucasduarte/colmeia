import { CalendarClock, Circle, FolderOpen, LibraryBig, Pencil, Play, Plus, Square, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { colon, gap, hourStyle, list, locale, plural, t } from '../lang';
import { calls, count, gaps, make } from '../steps';
import { call, useApp } from '../store';
import { TEMPLATES } from '../templates';
import type { Run, Schedule, Script, Step } from '../types';
import { ago, Button, Confirm, Dialog, Empty, IconButton } from '../ui';
import { LiveRecording, StartRecording } from './Recorder';
import { describe, Launch, ScheduleEditor } from './RunForms';
import { ScriptEditor } from './ScriptEditor';

const STATUS = { waiting: t('na fila'), running: t('rodando'), done: t('concluído'), error: t('falhou'), cancelled: t('cancelado'), skipped: t('sem linha na planilha') };

type Open =
  | { kind: 'edit' | 'run' | 'remove'; script: Script }
  | { kind: 'schedule'; script?: Script; schedule?: Schedule }
  | { kind: 'unschedule'; schedule: Schedule }
  | { kind: 'record' | 'templates' };

const fresh = (steps: Step[], name = ''): Open => ({ kind: 'edit', script: { id: '', name, updatedAt: '', limitMinutes: 0, options: { profileIds: [], atOnce: 1, closeAfter: false, headless: false, light: false, dataFile: null, dataMode: 'one' }, steps } });

/** Vem da busca rápida: `record` ou `run:<roteiro>`. */
function opening(start: string | undefined, scripts: Script[]): Open | null {
  if (start === 'record') return { kind: 'record' };
  const script = scripts.find((s) => start === `run:${s.id}`);
  return script ? { kind: 'run', script } : null;
}

export function Automation({ start }: { start?: string }) {
  const { data, runs, recording, attempt } = useApp();
  const [open, setOpen] = useState<Open | null>(() => opening(start, data.scripts));
  const close = () => setOpen(null);
  const create = () => setOpen(fresh([make('goto')]));
  const callers = (id: string) => data.scripts.filter((s) => s.id !== id && calls(s.steps, id)).map((s) => s.name);
  const scheduled = (id: string) => data.schedules.filter((s) => s.scriptId === id).length;
  return (
    <>
      <header className="page-head"><h1>{t('Automação')}</h1><span className="grow" /><Button icon={<LibraryBig size={16} />} onClick={() => setOpen({ kind: 'templates' })}>{t('Roteiros prontos')}</Button><Button icon={<Circle size={14} />} disabled={!!recording} onClick={() => setOpen({ kind: 'record' })}>{t('Gravar')}</Button><Button kind="primary" icon={<Plus size={16} />} onClick={create}>{t('Novo roteiro')}</Button></header>
      {recording && <LiveRecording recording={recording} onDone={(steps) => setOpen(fresh(steps))} />}
      {data.scripts.length === 0 ? <Empty title={t('Nenhum roteiro')}><p>{t('Um roteiro é uma lista de passos, como abrir, clicar e digitar, que roda em quantos perfis você escolher. Grave usando o navegador, comece por um pronto ou monte do zero.')}</p><div className="row"><Button kind="primary" icon={<Circle size={14} />} disabled={!!recording} onClick={() => setOpen({ kind: 'record' })}>{t('Gravar')}</Button><Button icon={<LibraryBig size={16} />} onClick={() => setOpen({ kind: 'templates' })}>{t('Roteiros prontos')}</Button></div></Empty> : (
        <ul className="list big">{data.scripts.map((s) => {
          const n = count(s.steps), holes = gaps(s.steps, data.scripts);
          return (
            <li key={s.id}>
              <button type="button" className="link grow clip" onClick={() => setOpen({ kind: 'edit', script: s })}><b>{s.name}</b><small>{plural(n, 'passo', 'passos')} · {t('editado {when}', { when: ago(s.updatedAt) })}{holes.length > 0 && <span className="warn" title={holes.join('\n')}> · {t('incompleto')}</span>}</small></button>
              <Button kind="primary" icon={<Play size={14} />} onClick={() => setOpen({ kind: 'run', script: s })}>{t('Executar')}</Button>
              <IconButton label={t('Agendar {name}', { name: s.name })} onClick={() => setOpen({ kind: 'schedule', script: s })}><CalendarClock size={16} /></IconButton>
              <IconButton label={t('Apagar {name}', { name: s.name })} onClick={() => setOpen({ kind: 'remove', script: s })}><Trash2 size={16} /></IconButton>
            </li>
          );
        })}</ul>
      )}
      {data.schedules.length > 0 && <section className="stack tight-stack"><h2>{t('Agendamentos')}</h2><ul className="list big">{data.schedules.map((s) => <ScheduleRow key={s.id} schedule={s} setOpen={setOpen} />)}</ul></section>}
      {runs.length > 0 && <section><h2>{t('Execuções')}</h2>{runs.map((r, i) => <RunCard key={r.id} run={r} latest={i === 0} />)}</section>}

      {open?.kind === 'record' && <StartRecording onClose={close} />}
      {open?.kind === 'templates' && <Dialog title={t('Roteiros prontos')} onClose={close}>
        <p className="note">{t('Abrem no editor. Troque os endereços e os seletores pelos do seu site e salve.')}</p>
        <ul className="list">{TEMPLATES.map((x) => <li key={x.name}><button type="button" className="link grow" onClick={() => setOpen(fresh(x.steps, x.name))}><b>{x.name}</b><small>{x.about}</small></button></li>)}</ul>
      </Dialog>}
      {open?.kind === 'edit' && <ScriptEditor script={open.script} onClose={close} />}
      {open?.kind === 'run' && <Launch script={open.script} onClose={close} />}
      {open?.kind === 'schedule' && <ScheduleEditor script={open.script} schedule={open.schedule} onClose={close} />}
      {open?.kind === 'remove' && <Confirm title={t('Apagar {name}?', { name: open.script.name })} action={t('Apagar roteiro')} onClose={close} onConfirm={() => attempt(() => call('delete_script', { id: open.script.id }), t('Roteiro apagado'))}><p>{callers(open.script.id).length > 0 && `${t('{names} chama este roteiro e vai falhar sem ele.', { names: list(callers(open.script.id)) })}${gap()}`}{scheduled(open.script.id) > 0 && `${t('Os agendamentos dele também saem.')}${gap()}`}{t('Os resultados já salvos continuam na pasta.')}</p></Confirm>}
      {open?.kind === 'unschedule' && <Confirm title={t('Apagar o agendamento?')} action={t('Apagar agendamento')} onClose={close} onConfirm={() => attempt(() => call('delete_schedule', { id: open.schedule.id }), t('Agendamento apagado'))}><p>{t('O roteiro continua na lista.')}</p></Confirm>}
    </>
  );
}

function ScheduleRow({ schedule: s, setOpen }: { schedule: Schedule; setOpen: (o: Open) => void }) {
  const { data, attempt } = useApp();
  const name = data.scripts.find((x) => x.id === s.scriptId)?.name ?? '';
  const n = s.options.profileIds.length;
  const next = s.nextRunAt && new Date(s.nextRunAt).toLocaleString(locale(), { weekday: 'short', day: 'numeric', month: 'short', hour: hourStyle(), minute: '2-digit' });
  return (
    <li>
      <span className="toggle"><input type="checkbox" role="switch" aria-label={t('Ligar agendamento de {name}', { name })} checked={s.enabled} onChange={() => attempt(() => call('save_schedule', { schedule: { ...s, enabled: !s.enabled } }))} /></span>
      <span className="grow clip"><b>{name}</b>
        <small>{describe(s.when)} · {plural(n, 'perfil', 'perfis')} · {next ? t('próxima: {when}', { when: next }) : t('desligado')}</small>
        {s.lastProblem && <small className="warn wrap">{t('Da última vez {problem}', { problem: s.lastProblem })}</small>}
      </span>
      <IconButton label={t('Editar agendamento de {name}', { name })} onClick={() => setOpen({ kind: 'schedule', schedule: s })}><Pencil size={16} /></IconButton>
      <IconButton label={t('Apagar agendamento de {name}', { name })} onClick={() => setOpen({ kind: 'unschedule', schedule: s })}><Trash2 size={16} /></IconButton>
    </li>
  );
}

const show = (v: unknown) => { const text = typeof v === 'string' ? v : JSON.stringify(v); return text.length > 400 ? `${text.slice(0, 400)}…` : text; };

function RunCard({ run, latest }: { run: Run; latest: boolean }) {
  const { attempt } = useApp();
  const done = run.profiles.filter((p) => p.status !== 'waiting' && p.status !== 'running').length;
  const failed = run.profiles.filter((p) => p.status === 'error').length;
  return (
    <details className="card run" open={latest || !run.finishedAt}>
      <summary><b>{run.scriptName}</b> <span className="dim">{ago(run.startedAt)}{run.scheduled ? ` · ${t('agendado')}` : run.assistant && ` · ${t('pedido por um assistente')}`}</span><span className="grow" /><span className={failed ? 'warn' : 'dim'}>{t('{done} de {total}', { done, total: run.profiles.length })}{failed > 0 && ` · ${plural(failed, 'com falha', 'com falha')}`}{run.cancelled && ` · ${t('cancelada')}`}</span>
        {!run.finishedAt && <IconButton label={t('Cancelar execução')} disabled={run.cancelled} onClick={(e) => { e.preventDefault(); call('cancel_run', { id: run.id }); }}><Square size={15} /></IconButton>}
        <IconButton label={t('Abrir pasta de resultados')} onClick={(e) => { e.preventDefault(); attempt(() => call('open_folder', { which: run.id })); }}><FolderOpen size={16} /></IconButton>
      </summary>
      {run.problem && <p className="alert">{t('Falha ao {problem}', { problem: run.problem })}</p>}
      <ul className="list">{run.profiles.map((p) => (
        <li key={p.profileId}>
          <span className="grow clip"><b>{p.name}</b>
            {p.message && <small className="warn wrap">{p.message}</small>}
            {p.saved > 0 && <small>{plural(p.saved, '{n} linha salva na planilha', '{n} linhas salvas na planilha')}</small>}
            {Object.entries(p.data).map(([k, v]) => <small key={k} className="wrap">{k}{colon()}{show(v)}</small>)}
            {p.log.length > 0 && <details className="log"><summary>{plural(p.log.length, 'aviso', 'avisos')}</summary>{p.log.map((l, i) => <small key={i} className="wrap">{l}</small>)}</details>}
          </span>
          <span className={p.status === 'error' ? 'warn' : 'dim'}>{p.status === 'running' ? (!p.step ? t('abrindo…') : p.rows > 1 ? t('linha {row} de {rows}, passo {step}', { row: p.row, rows: p.rows, step: p.step }) : t('passo {step}', { step: p.step })) : STATUS[p.status]}</span>
        </li>
      ))}</ul>
    </details>
  );
}
