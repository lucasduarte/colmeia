import { useEffect, useState } from 'react';
import { colon, locale, plural, t } from '../lang';
import { call, useApp } from '../store';
import type { Traffic, Usage } from '../types';
import { bytes, Empty } from '../ui';

const PERIODS = [[1, t('Hoje')], [7, plural(7, 'dia', 'dias')], [30, plural(30, 'dia', 'dias')], [90, plural(90, 'dia', 'dias')]] as const;
const all = (t: Traffic) => t.up + t.down;
const sum = (list: Traffic[]) => list.reduce((n, t) => n + all(t), 0);
const day = (key: string, options: Intl.DateTimeFormatOptions) => new Date(`${key}T12:00`).toLocaleDateString(locale(), options);

/** O núcleo só devolve os dias com consumo; os vazios também precisam aparecer no gráfico. */
function fill(days: Traffic[], period: number): Traffic[] {
  return Array.from({ length: period }, (_, i) => {
    const d = new Date();
    d.setDate(d.getDate() - (period - 1 - i));
    const key = [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, '0')).join('-');
    return days.find((x) => x.key === key) ?? { key, site: '', up: 0, down: 0 };
  });
}

export function UsagePage() {
  const { data, attempt } = useApp();
  const [period, setPeriod] = useState(7);
  const [usage, setUsage] = useState<Usage | null>(null);
  useEffect(() => {
    let on = true;
    const load = async () => { const u = await call<Usage>('usage', { days: period }); if (on) setUsage(u); };
    attempt(load);
    const timer = setInterval(() => load().catch(() => {}), 10_000);
    return () => { on = false; clearInterval(timer); };
  }, [period, attempt]);

  const days = fill(usage?.days ?? [], period);
  const top = Math.max(1, ...days.map(all));
  const profiles = [...Map.groupBy(usage?.sites ?? [], (t) => t.key)]
    .map(([id, sites]) => ({ id, name: data.profiles.find((p) => p.id === id)?.name ?? t('Perfil apagado'), sites: [...sites].sort((a, b) => all(b) - all(a)), total: sum(sites) }))
    .sort((a, b) => b.total - a.total);
  const total = sum(usage?.days ?? []);

  return (
    <>
      <header className="page-head"><h1>{t('Consumo')}</h1>
        <div className="segmented" role="radiogroup" aria-label={t('Período')}>{PERIODS.map(([n, label]) => <button key={n} type="button" role="radio" aria-checked={period === n} onClick={() => setPeriod(n)}>{label}</button>)}</div>
      </header>
      {usage && !total ? <Empty title={t('Nada medido neste período')}><p>{t('O consumo é medido nos perfis que usam proxy ou WireGuard. Os outros saem direto para a internet.')}</p></Empty> : usage && <div className="stack narrow">
        <div className="card">
          <p><b className="figure">{bytes(total)}</b> <span className="dim">{t('{down} recebidos e {up} enviados', { down: bytes(usage.days.reduce((n, d) => n + d.down, 0)), up: bytes(usage.days.reduce((n, d) => n + d.up, 0)) })}</span></p>
          {period > 1 && <>
            <div className="bars" role="img" aria-label={t('Consumo por dia; o maior foi {size}', { size: bytes(top) })}>
              {days.map((d) => <div key={d.key} title={`${day(d.key, { weekday: 'long', day: 'numeric', month: 'long' })}${colon()}${bytes(all(d))}`}><i style={{ height: `${(all(d) / top) * 100}%` }} /></div>)}
            </div>
            <div className="row dim bars-axis"><span>{day(days[0].key, { day: 'numeric', month: 'short' })}</span><span className="grow" /><span>{t('hoje')}</span></div>
          </>}
        </div>
        <div className="card">
          <h2>{t('Por perfil')}</h2>
          {profiles.map((p) => (
            <details key={p.id} className="usage">
              <summary><span className="clip">{p.name}</span><span className="bar"><i style={{ width: `${(p.total / profiles[0].total) * 100}%` }} /></span><span>{bytes(p.total)}</span></summary>
              <table><thead><tr><th>{t('Site')}</th><th>{t('Recebido')}</th><th>{t('Enviado')}</th></tr></thead>
                <tbody>{p.sites.slice(0, 30).map((s) => <tr key={s.site}><td>{s.site}</td><td>{bytes(s.down)}</td><td>{bytes(s.up)}</td></tr>)}</tbody></table>
              {p.sites.length > 30 && <p className="note">{plural(p.sites.length, 'Os 30 maiores de {n} site.', 'Os 30 maiores de {n} sites.')}</p>}
            </details>
          ))}
          <p className="note">{t('Só entram perfis com proxy ou WireGuard. A conta é do que passou pela Colmeia; o seu fornecedor de proxy pode somar um pouco diferente.')}</p>
        </div>
      </div>}
    </>
  );
}
