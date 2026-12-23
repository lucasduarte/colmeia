import { open } from '@tauri-apps/plugin-dialog';
import { FileSpreadsheet, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { clock, gap, hourStyle, lang, list, locale, plural, t, week } from '../lang';
import { rich } from '../rich';
import { gaps } from '../steps';
import { call, useApp } from '../store';
import type { RunOptions, Schedule, Script, When } from '../types';
import { Button, Dialog, Field, IconButton, NumberInput, Toggle } from '../ui';

interface Preview { columns: string[]; count: number }

/** Escolhas da última vez; na primeira, os perfis que já estão abertos. */
function useDefaults(script?: Script): RunOptions {
  const { data, sessions } = useApp();
  const live = data.profiles.filter((p) => !p.deletedAt).map((p) => p.id);
  if (script?.options.profileIds.length) return { ...script.options, profileIds: script.options.profileIds.filter((id) => live.includes(id)) };
  return { profileIds: sessions.running.map((r) => r.profileId), atOnce: 3, closeAfter: true, headless: false, light: false, dataFile: null, dataMode: 'one' };
}

export function Launch({ script, onClose }: { script: Script; onClose: () => void }) {
  const { data, attempt } = useApp();
  const [options, setOptions] = useState(useDefaults(script));
  const [busy, setBusy] = useState(false);
  const n = options.profileIds.length;
  const holes = gaps(script.steps, data.scripts);
  const run = async () => {
    setBusy(true);
    if (await attempt(() => call('run_script', { id: script.id, options }))) onClose();
    else setBusy(false);
  };
  return (
    <Dialog title={t('Executar {name}', { name: script.name })} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!n || busy || holes.length > 0} onClick={run}>{plural(n, 'Executar em {n} perfil', 'Executar em {n} perfis')}</Button></>}>
      {holes.length > 0 && <div className="alert"><b>{t('Complete o roteiro antes de executar:')}</b><ul className="bullets">{holes.slice(0, 6).map((h) => <li key={h}>{h}</li>)}</ul>{holes.length > 6 && t('e mais {more}', { more: holes.length - 6 })}</div>}
      <Options value={options} onChange={setOptions} />
    </Dialog>
  );
}

const DAYS = [t('Dom'), t('Seg'), t('Ter'), t('Qua'), t('Qui'), t('Sex'), t('Sáb')];
const pad = (n: number) => String(n).padStart(2, '0');
const inOneHour = () => { const d = new Date(Date.now() + 3600e3); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:00`; };

/** Em espanhol, uma hora é no singular: "a la 1:00". */
const oneOClock = (text: string) => (lang() === 'es' ? text.replace(/\ba las (0?1:)/, 'a la $1') : text);

export function describe(w: When): string {
  switch (w.type) {
    case 'once': return oneOClock(t('Uma vez, em {date}', { date: new Date(w.at).toLocaleString(locale(), { day: 'numeric', month: 'long', hour: hourStyle(), minute: '2-digit' }) }));
    case 'daily': return oneOClock(!w.days.length || w.days.length === 7 ? t('Todo dia às {time}', { time: clock(w.time) }) : t('{days} às {time}', { days: list(week().filter((d) => w.days.includes(d)).map((d) => DAYS[d])), time: clock(w.time) }));
    case 'monthly': return oneOClock(t('Todo dia {day} do mês às {time}', { day: lang() === 'fr' && w.day === 1 ? '1er' : w.day, time: clock(w.time) }));
    case 'every': return w.minutes === 1 ? t('A cada minuto') : w.minutes % 60 ? plural(w.minutes, 'A cada {n} minuto', 'A cada {n} minutos') : w.minutes === 60 ? t('A cada hora') : plural(w.minutes / 60, 'A cada {n} hora', 'A cada {n} horas');
  }
}

export function ScheduleEditor({ schedule, script, onClose }: { schedule?: Schedule; script?: Script; onClose: () => void }) {
  const { data, attempt } = useApp();
  const [scriptId, setScriptId] = useState(schedule?.scriptId ?? script?.id ?? data.scripts[0]?.id ?? '');
  const [when, setWhen] = useState<When>(schedule?.when ?? { type: 'daily', time: '09:00', days: [] });
  const [catchUp, setCatchUp] = useState(schedule?.catchUp ?? false);
  const defaults = useDefaults(script);
  const [options, setOptions] = useState(schedule?.options ?? defaults);
  const change = (type: When['type']) => {
    const time = 'time' in when ? when.time : '09:00';
    setWhen(type === 'once' ? { type, at: inOneHour() } : type === 'daily' ? { type, time, days: [] } : type === 'monthly' ? { type, day: 1, time } : { type, minutes: 60 });
  };
  const known = options.profileIds.filter((id) => data.profiles.some((p) => p.id === id && !p.deletedAt)).length;
  const [busy, setBusy] = useState(false);
  const holes = gaps(data.scripts.find((s) => s.id === scriptId)?.steps ?? [], data.scripts);
  // Um agendamento de uma vez só se desliga depois de rodar; dar outra data a ele é pedir de novo.
  const again = when.type === 'once' && JSON.stringify(when) !== JSON.stringify(schedule?.when);
  const enabled = !schedule || schedule.enabled || again;
  const submit = async () => {
    setBusy(true);
    const value = { ...(schedule ?? { id: '' }), scriptId, when, catchUp, options, enabled };
    if (await attempt(() => call('save_schedule', { schedule: value }), t('Agendamento salvo'))) onClose();
    else setBusy(false);
  };
  return (
    <Dialog title={schedule ? t('Editar agendamento') : t('Agendar roteiro')} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!known || !scriptId || busy} onClick={submit}>{t('Salvar agendamento')}</Button></>}>
      {!enabled && <p className="note">{t('Este agendamento está desligado e continua assim depois de salvo.')}</p>}
      <Field label={t('Roteiro')}><select value={scriptId} onChange={(e) => setScriptId(e.target.value)}>{data.scripts.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}</select></Field>
      {holes.length > 0 && <p className="alert">{holes.length > 1 ? t('Este roteiro está incompleto e vai falhar: {gap} (e mais {more}).', { gap: holes[0], more: holes.length - 1 }) : t('Este roteiro está incompleto e vai falhar: {gap}.', { gap: holes[0] })}</p>}
      <div className="cols">
        <Field label={t('Quando')}><select value={when.type} onChange={(e) => change(e.target.value as When['type'])}><option value="daily">{t('Todo dia ou dias da semana')}</option><option value="monthly">{t('Todo mês')}</option><option value="every">{t('De tempos em tempos')}</option><option value="once">{t('Uma vez')}</option></select></Field>
        {when.type === 'once' && <Field label={t('Data e hora')}><input type="datetime-local" value={when.at} onChange={(e) => setWhen({ ...when, at: e.target.value })} /></Field>}
        {when.type === 'every' && <Field label={t('Intervalo em minutos')}><NumberInput whole min={1} max={43200} value={when.minutes} onChange={(minutes) => setWhen({ ...when, minutes })} /></Field>}
        {(when.type === 'daily' || when.type === 'monthly') && (
          <div className="row">
            {when.type === 'monthly' && <Field label={t('Dia')}><NumberInput whole min={1} max={31} value={when.day} onChange={(day) => setWhen({ ...when, day })} /></Field>}
            <Field label={t('Hora')}><input type="time" value={when.time} onChange={(e) => setWhen({ ...when, time: e.target.value })} /></Field>
          </div>
        )}
      </div>
      {when.type === 'daily' && (
        <fieldset className="field"><legend>{t('Dias')}</legend>
          <div className="days">{week().map((i) => <label key={i}><input type="checkbox" checked={when.days.includes(i)} onChange={() => setWhen({ ...when, days: when.days.includes(i) ? when.days.filter((x) => x !== i) : [...when.days, i] })} />{DAYS[i]}</label>)}</div>
          <small>{t('Sem nenhum marcado, roda todo dia.')}</small>
        </fieldset>
      )}
      {when.type === 'monthly' && when.day > 28 && <p className="note">{t('Em meses mais curtos, roda no último dia.')}</p>}
      <Toggle label={t('Recuperar se perder a hora')} hint={t('Se o app estava fechado ou o computador desligado, roda assim que voltar.')} checked={catchUp} onChange={setCatchUp} />
      {!data.settings.closeToTray && <p className="note">{t('Agendamentos só rodam com o app aberto. Em API e ajustes, ligue “Ao fechar a janela, continuar na bandeja”.')}</p>}
      <Options value={options} onChange={setOptions} />
    </Dialog>
  );
}

function Options({ value: o, onChange }: { value: RunOptions; onChange: (o: RunOptions) => void }) {
  const { data } = useApp();
  const live = data.profiles.filter((p) => !p.deletedAt);
  const pick = (profileIds: string[]) => onChange({ ...o, profileIds });
  const [sheet, setSheet] = useState<Preview | string | null>(null);
  useEffect(() => {
    let current = true;
    setSheet(null);
    if (o.dataFile) call<Preview>('read_sheet', { path: o.dataFile }).then((s) => current && setSheet(s), (e) => current && setSheet(String(e)));
    return () => { current = false; };
  }, [o.dataFile]);
  const choose = async () => {
    const f = await open({ filters: [{ name: t('Planilha ou texto'), extensions: ['xlsx', 'xls', 'ods', 'csv', 'tsv', 'txt'] }] });
    if (typeof f === 'string') onChange({ ...o, dataFile: f });
  };
  return (
    <>
      <div className="field"><span>{t('Planilha de dados')}</span>
        <div className="row">
          {o.dataFile ? <><input readOnly aria-label={t('Planilha')} value={o.dataFile} /><Button onClick={choose}>{t('Trocar…')}</Button><IconButton label={t('Não usar planilha')} onClick={() => onChange({ ...o, dataFile: null })}><X size={16} /></IconButton></>
            : <><Button icon={<FileSpreadsheet size={16} />} onClick={choose}>{t('Escolher…')}</Button><small>{t('Opcional. Cada coluna vira uma variável do roteiro.')}</small></>}
        </div>
        {typeof sheet === 'string' && <small className="warn">{sheet}</small>}
        {sheet && typeof sheet !== 'string' && <small>{plural(sheet.count, '{n} linha.', '{n} linhas.')}{gap()}{rich('Variáveis: {list}', { list: sheet.columns.map((c) => <code key={c}>{`{{${c}}} `}</code>) })}</small>}
        {o.dataFile && (
          <div className="segmented" role="radiogroup" aria-label={t('Como usar as linhas')}>
            <button type="button" role="radio" aria-checked={o.dataMode === 'one'} onClick={() => onChange({ ...o, dataMode: 'one' })}>{t('Uma linha por perfil')}</button>
            <button type="button" role="radio" aria-checked={o.dataMode === 'all'} onClick={() => onChange({ ...o, dataMode: 'all' })}>{t('Todas as linhas, repartidas')}</button>
          </div>
        )}
        {o.dataFile && <small>{t('As linhas seguem a ordem dos perfis. Se houver uma coluna “{column}”, vale o nome escrito nela.', { column: t('Perfil') })}</small>}
      </div>
      <div className="cols">
        <Field label={t('Quantos ao mesmo tempo')}><NumberInput whole min={1} max={20} value={o.atOnce} onChange={(atOnce) => onChange({ ...o, atOnce })} /></Field>
        <label className="check end"><input type="checkbox" checked={o.closeAfter} onChange={(e) => onChange({ ...o, closeAfter: e.target.checked })} /> {t('Fechar os que o roteiro abrir')}</label>
      </div>
      <Field label={t('Janela')} hint={o.light ? `${t('Gasta menos memória, mas não carrega extensões e os sites percebem mais fácil.')}${data.light ? '' : `${gap()}${t('Baixe-o em Motores antes de rodar.')}`}` : o.headless ? t('Roda escondido. Alguns sites percebem e pedem confirmação.') : t('Vale para os perfis que o roteiro abrir; os já abertos ficam como estão.')}>
        <select value={o.light ? 'light' : o.headless ? 'headless' : ''} onChange={(e) => onChange({ ...o, headless: e.target.value === 'headless', light: e.target.value === 'light' })}>
          <option value="">{t('Abrir com janela')}</option><option value="headless">{t('Sem janela, no motor de cada perfil')}</option><option value="light">{t('Sem janela, no motor leve')}</option>
        </select>
      </Field>
      <div className="field"><span>{t('Perfis')}</span>
        <div className="row"><Button kind="ghost" onClick={() => pick(live.map((p) => p.id))}>{t('Marcar todos')}</Button>{data.groups.map((g) => <Button key={g.id} kind="ghost" onClick={() => pick(live.filter((p) => p.groupId === g.id).map((p) => p.id))}>{g.name}</Button>)}<Button kind="ghost" onClick={() => pick([])}>{t('Limpar')}</Button></div>
        <ul className="list people">{live.map((p) => <li key={p.id}><label><input type="checkbox" checked={o.profileIds.includes(p.id)} onChange={(e) => pick(live.filter((x) => (x.id === p.id ? e.target.checked : o.profileIds.includes(x.id))).map((x) => x.id))} /> {p.name}</label></li>)}</ul>
      </div>
    </>
  );
}
