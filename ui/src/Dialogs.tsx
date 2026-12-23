import { useRef, useState } from 'react';
import { gap, t } from './lang';
import type { Question } from './pending';
import { call, useApp } from './store';
import { Button, country, Dialog, Field, plain } from './ui';

/** Uma pergunta aparece no lugar da anterior: o segundo clique de um duplo não pode responder a ela. */
function useCalm() {
  const [since] = useState(() => performance.now());
  return (act: () => void) => () => { if (performance.now() - since > 500) act(); };
}

/** O proxy saiu por outro país: abrir assim pode fazer o site desconfiar da conta. */
function CountryDialog({ q }: { q: Question }) {
  const { data, answer } = useApp();
  const calm = useCalm();
  const one = q.ids.length === 1;
  const close = () => answer(q, q.ids, null);
  return (
    <Dialog title={t('O proxy mudou de país')} onClose={calm(close)} footer={<><Button onClick={calm(close)}>{t('Não abrir')}</Button><Button kind="danger" onClick={calm(() => answer(q, q.ids, { acceptCountry: true }))}>{one ? t('Abrir mesmo assim') : t('Abrir os {n} mesmo assim', { n: q.ids.length })}</Button></>}>
      <p>{one ? t('Este perfil não foi aberto.') : t('Estes perfis não foram abertos.')}{gap()}{t('Fuso, idioma e localização passariam a ser os do novo país, e os sites podem desconfiar da mudança.')}</p>
      <ul className="list">{q.ids.map((id) => {
        const p = data.profiles.find((x) => x.id === id);
        const to = data.proxies.find((x) => x.id === p?.proxyId)?.lastCheck?.countryCode;
        return <li key={id}><b className="grow clip">{p?.name}</b><span className="dim">{p?.lastCountry ? country(p.lastCountry) : '?'} → {to ? country(to) : '?'}</span></li>;
      })}</ul>
      <p className="note">{t('Dá para desligar esta pergunta em API e ajustes.')}</p>
    </Dialog>
  );
}

/** Um perfil por vez: cada um pode ter a sua senha. */
function PasswordDialog({ q }: { q: Question }) {
  const { data, answer } = useApp();
  const calm = useCalm();
  const [password, setPassword] = useState('');
  const [id, ...rest] = q.ids;
  const name = data.profiles.find((p) => p.id === id)?.name;
  const submit = () => answer(q, [id], { password });
  return (
    <Dialog title={name === undefined ? t('Senha de perfil') : t('Senha de {name}', { name })} onClose={calm(() => answer(q, q.ids, null))}
      footer={<>{rest.length > 0 && <><span className="note">{t('Faltam mais {n}', { n: rest.length })}</span><span className="grow" /><Button onClick={calm(() => answer(q, [id], null))}>{t('Pular')}</Button></>}<Button kind="primary" disabled={!password} onClick={submit}>{t('Abrir')}</Button></>}>
      <form onSubmit={(e) => { e.preventDefault(); if (password) submit(); }}>
        <Field label={t('Senha')} hint={q.options.password && <span className="warn">{t('Senha incorreta. Tente de novo.')}</span>}><input autoFocus type="password" autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} /></Field>
      </form>
    </Dialog>
  );
}

/** Link vindo de outro programa, sem um perfil definido para o site. */
function LinkDialog({ url }: { url: string }) {
  const { data, sessions, attempt, notify, openLink } = useApp();
  const calm = useCalm();
  const [query, setQuery] = useState('');
  const [always, setAlways] = useState(false);
  const site = URL.canParse(url) ? new URL(url).hostname.replace(/^www\./, '') : url;
  const running = new Set(sessions.running.map((r) => r.profileId));
  const list = data.profiles.filter((p) => !p.deletedAt && plain(p.name).includes(plain(query.trim())))
    .sort((a, b) => Number(running.has(b.id)) - Number(running.has(a.id)) || Number(b.favorite) - Number(a.favorite));
  return (
    <Dialog title={t('Abrir com qual perfil?')} onClose={calm(() => { attempt(() => call('dismiss_link', { url })); })}>
      <p className="note clip" title={url}>{url}</p>
      <input type="search" autoFocus aria-label={t('Buscar perfil')} placeholder={t('Buscar perfil')} value={query} onChange={(e) => setQuery(e.target.value)} />
      <ul className="list people">{list.slice(0, 60).map((p) => (
        <li key={p.id}><button type="button" className="link grow row" onClick={calm(() => { notify(true, t('Abrindo o link em {name}', { name: p.name })); openLink({ id: p.id, url, always }); })}>
          <i className={running.has(p.id) ? 'hex on' : 'hex'} style={{ '--c': p.color } as React.CSSProperties} /><b className="grow clip">{p.name}</b>{running.has(p.id) && <span className="dim">{t('aberto')}</span>}
        </button></li>
      ))}</ul>
      <label className="check"><input type="checkbox" checked={always} onChange={(e) => setAlways(e.target.checked)} /> {t('Sempre abrir {site} neste perfil', { site })}</label>
    </Dialog>
  );
}

/** Uma de cada vez, e a que está na tela fica até ser respondida: trocada por outra igual, o clique levaria o link ao perfil errado. */
export function Dialogs() {
  const { sessions, questions, sent } = useApp();
  const shown = useRef<string | null>(null);
  const waiting = sessions.links.filter((l) => !sent.includes(l));
  // A pergunta vem antes de outro link: a de um que não abriu é sobre ele.
  if (!shown.current || !waiting.includes(shown.current)) shown.current = questions.length ? null : waiting[0] ?? null;
  if (shown.current) return <LinkDialog key={shown.current} url={shown.current} />;
  const [q] = questions;
  if (!q) return null;
  return q.kind === 'country' ? <CountryDialog key={q.key} q={q} /> : <PasswordDialog key={`${q.key} ${q.ids[0]}`} q={q} />;
}
