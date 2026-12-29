import { open } from '@tauri-apps/plugin-dialog';
import { FolderOpen, Pencil, Plus, RefreshCw, Trash2, Wifi, X } from 'lucide-react';
import { useState } from 'react';
import { gap, list, plural, stop, t } from '../lang';
import { few, marked } from '../profiles';
import { removable } from '../proxies';
import { rich } from '../rich';
import { call, useApp } from '../store';
import type { Proxy } from '../types';
import { ago, Button, Confirm, country, Dialog, Empty, Field, IconButton, NumberInput, PickAll } from '../ui';

const KINDS = { http: 'HTTP', socks5: 'SOCKS5', wireguard: 'WireGuard' };

export function Proxies() {
  const { data, sessions, attempt, notify } = useApp();
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<Proxy | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [removing, setRemoving] = useState<Proxy[] | null>(null);
  const [testing, setTesting] = useState<Set<string>>(new Set());
  const [changing, setChanging] = useState<Set<string>>(new Set());
  const [asking, setAsking] = useState<Proxy | null>(null);
  const ids = marked(data.proxies, picked), inTest = marked(data.proxies, testing).length;
  const toggle = (id: string) => setPicked((s) => { const n = new Set(s); if (!n.delete(id)) n.add(id); return n; });

  const openWith = (id: string) => data.profiles.filter((p) => p.proxyId === id && sessions.running.some((r) => r.profileId === p.id));
  const changeIp = async (p: Proxy) => {
    setChanging((s) => new Set(s).add(p.id));
    await attempt(async () => { const n = await call<Proxy>('change_ip', { id: p.id }); notify(true, t('{name}: novo IP {ip}', { name: p.name, ip: n.lastCheck?.ip ?? '' })); });
    setChanging((s) => { const n = new Set(s); n.delete(p.id); return n; });
  };

  const test = async (list: Proxy[]) => {
    setTesting((t) => new Set([...t, ...list.map((p) => p.id)]));
    const queue = [...list];
    // Poucos por vez, para não estourar o limite do serviço que informa a localização.
    await Promise.all(Array.from({ length: 4 }, async () => {
      for (let p = queue.shift(); p; p = queue.shift()) {
        const { id } = p;
        await call('check_proxy', { id }).catch((e) => notify(false, String(e)));
        setTesting((t) => { const n = new Set(t); n.delete(id); return n; });
      }
    }));
  };

  return (
    <>
      <header className="page-head"><h1>{t('Proxies')}</h1><span className="grow" />
        {data.proxies.length > 0 && <Button icon={<Wifi size={16} />} disabled={inTest > 0} onClick={() => test(data.proxies)}>{inTest ? t('Testando {n}', { n: inTest }) : t('Testar todos')}</Button>}
        <Button kind="primary" icon={<Plus size={16} />} onClick={() => setAdding(true)}>{t('Adicionar proxies')}</Button>
      </header>
      {ids.length > 0 && (
        <div className="bulk" role="toolbar" aria-label={t('Ações nos proxies selecionados')}>
          <b>{plural(ids.length, 'selecionado', 'selecionados')}</b>
          <Button kind="ghost" icon={<Trash2 size={15} />} onClick={() => setRemoving(data.proxies.filter((p) => picked.has(p.id)))}>{t('Apagar')}</Button>
        </div>
      )}
      {data.proxies.length === 0 ? <Empty title={t('Nenhum proxy')}><p>{t('Cole uma lista do seu fornecedor. Fuso, idioma e localização dos perfis passam a acompanhar o país de cada proxy.')}</p><Button kind="primary" icon={<Plus size={16} />} onClick={() => setAdding(true)}>{t('Adicionar proxies')}</Button></Empty> : (
        <div className="table-wrap"><table>
          <thead><tr><th className="tight"><PickAll all={data.proxies.map((p) => p.id)} picked={ids} onChange={setPicked} /></th><th>{t('Nome')}</th><th>{t('Tipo')}</th><th>{t('Saída')}</th><th>{t('Fuso')}</th><th>{t('Resposta')}</th><th>{t('Usado por')}</th><th className="tight"><span className="sr">{t('Ações')}</span></th></tr></thead>
          <tbody>{data.proxies.map((p) => {
            const c = p.lastCheck;
            const users = data.profiles.filter((x) => x.proxyId === p.id && !x.deletedAt);
            return (
              <tr key={p.id} aria-selected={picked.has(p.id)}>
                <td className="tight"><input type="checkbox" aria-label={t('Selecionar {name}', { name: p.name })} checked={picked.has(p.id)} onChange={() => toggle(p.id)} /></td>
                <td><b>{p.name}</b>{p.name !== `${p.host}:${p.port}` && <small className="block">{p.host}:{p.port}</small>}{p.username && <small className="any">{t('usuário {user}', { user: p.username })}</small>}</td>
                <td>{KINDS[p.kind]}</td>
                <td>{changing.has(p.id) ? <span className="dim">{t('trocando de IP…')}</span> : testing.has(p.id) ? <span className="dim">{t('testando…')}</span> : !c ? <span className="dim">{t('não testado')}</span> : c.ok ? <>{c.ip}<small className="block">{list([c.city, country(c.countryCode, c.country)].filter(Boolean))}</small></> : <span className="warn">{c.error}</span>}</td>
                <td className="dim">{c?.ok ? c.timezone : '—'}</td>
                <td className="dim" title={c ? t('Testado {when}', { when: ago(c.checkedAt) }) : ''}>{c?.ok ? t('{n} ms', { n: c.latencyMs }) : '—'}</td>
                <td className={users.length > 1 ? 'warn' : 'dim'} title={list(users.map((u) => u.name))}>{users.length === 0 ? '—' : users.length === 1 ? users[0].name : plural(users.length, 'perfil', 'perfis')}</td>
                <td className="tight actions">
                  {p.changeUrl && <IconButton label={t('Trocar o IP de {name}', { name: p.name })} disabled={changing.has(p.id)} onClick={() => (openWith(p.id).length ? setAsking(p) : changeIp(p))}><RefreshCw size={16} className={changing.has(p.id) ? 'spin' : ''} /></IconButton>}
                  <IconButton label={t('Testar {name}', { name: p.name })} disabled={testing.has(p.id) || changing.has(p.id)} onClick={() => test([p])}><Wifi size={16} /></IconButton>
                  <IconButton label={t('Editar {name}', { name: p.name })} onClick={() => setEditing(p)}><Pencil size={16} /></IconButton>
                  <IconButton label={t('Apagar {name}', { name: p.name })} onClick={() => setRemoving([p])}><Trash2 size={16} /></IconButton>
                </td>
              </tr>
            );
          })}</tbody>
        </table></div>
      )}
      <Direct />
      {adding && <Import onClose={() => setAdding(false)} onAdded={test} />}
      {editing && <Edit proxy={editing} onClose={() => setEditing(null)} />}
      {asking && <Confirm title={t('Trocar o IP com perfis abertos?')} action={t('Trocar IP')} onClose={() => setAsking(null)} onConfirm={() => changeIp(asking)}><p>{t('{names}: o IP muda no meio do uso, e alguns sites pedem login de novo quando isso acontece.', { names: list(openWith(asking.id).map((p) => p.name)) })}</p></Confirm>}
      {removing && <Remove proxies={removing} onClose={() => setRemoving(null)} onDone={() => setPicked((s) => new Set([...s].filter((id) => !removing.some((p) => p.id === id))))} />}
    </>
  );
}

/** Apaga os que nenhum perfil usa. Os outros ficam, e a pergunta já diz quais e por causa de quem. */
function Remove({ proxies, onClose, onDone }: { proxies: Proxy[]; onClose: () => void; onDone: () => void }) {
  const { data, attempt } = useApp();
  const { free, used } = removable(proxies, data.profiles);
  const kept = used.length > 0 && <ul className="list people kept">{used.map(({ proxy, users }) => <li key={proxy.id}><b>{proxy.name}</b><span className="dim">{few(users)}</span></li>)}</ul>;
  if (!free.length) return (
    <Dialog title={used.length === 1 ? t('{name} está em uso', { name: used[0].proxy.name }) : t('Todos estão em uso')} onClose={onClose} footer={<Button onClick={onClose}>{t('Fechar')}</Button>}>
      <p>{t('Um proxy em uso por algum perfil, inclusive na lixeira, não pode ser apagado.')}</p>{kept}
    </Dialog>
  );
  return (
    <Confirm title={free.length === 1 ? t('Apagar {name}?', { name: free[0].name }) : plural(free.length, 'Apagar {n} proxy?', 'Apagar {n} proxies?')} action={free.length === 1 ? t('Apagar proxy') : t('Apagar proxies')} onClose={onClose}
      onConfirm={async () => { if (await attempt(() => call('delete_proxies', { ids: free.map((p) => p.id) }), free.length === 1 ? t('Proxy apagado') : t('Proxies apagados'))) onDone(); }}>
      <p>{free.length > 1 && `${few(free.map((p) => p.name))}${stop()}${gap()}`}{t('Não dá para desfazer.')}</p>
      {kept && <><p>{plural(used.length, '{n} continua na lista, por estar em uso:', '{n} continuam na lista, por estarem em uso:')}</p>{kept}</>}
    </Confirm>
  );
}

/** Os endereços que saem pela conexão do computador, mesmo nos perfis com proxy. */
function Direct() {
  const { data, change } = useApp();
  const list = data.settings.directSites;
  const [text, setText] = useState('');
  const add = async () => { if (await change({ directSites: [...list, text] }, t('Vale na hora, também para os perfis abertos'))) setText(''); };
  return (
    <section className="card">
      <h2>{t('Endereços que nunca usam proxy')}</h2>
      <p className="note">{rich('Eles abrem pela sua conexão normal, mesmo nos perfis com proxy, e não gastam os dados dele. Cada site vale também para os subdomínios. <b>Esses sites veem o seu IP real.</b>')}</p>
      <form className="row" onSubmit={(e) => { e.preventDefault(); if (text.trim()) add(); }}>
        <input aria-label={t('Endereço que nunca usa proxy')} spellCheck={false} placeholder={t('banco.com.br, 192.168.0.0/24')} value={text} onChange={(e) => setText(e.target.value)} />
        <button className="btn" type="submit" disabled={!text.trim()}><Plus size={16} />{t('Adicionar')}</button>
      </form>
      {list.length > 0 && <ul className="chips sites" aria-label={t('Endereços sem proxy')}>{list.map((s) => <li key={s} className="tag">{s}<button type="button" aria-label={t('Voltar a usar o proxy em {site}', { site: s })} title={t('Voltar a usar o proxy')} onClick={() => change({ directSites: list.filter((x) => x !== s) })}><X size={13} /></button></li>)}</ul>}
    </section>
  );
}

function Import({ onClose, onAdded }: { onClose: () => void; onAdded: (p: Proxy[]) => void }) {
  const { data, attempt, notify } = useApp();
  const [lines, setLines] = useState('');
  const conf = /\[interface\]/i.test(lines);
  const count = conf ? 1 : lines.split('\n').filter((l) => l.trim()).length;
  const [busy, setBusy] = useState(false);
  const bring = async (work: () => Promise<Proxy[]>) => {
    setBusy(true);
    await attempt(async () => { const all = await work(); const added = all.filter((p) => !data.proxies.some((x) => x.id === p.id)); onClose(); if (added.length < all.length) notify(true, added.length ? plural(all.length - added.length, 'já estavam na lista', 'já estavam na lista') : t('Já estava tudo na lista')); onAdded(added); });
    setBusy(false);
  };
  const add = () => bring(() => call('import_proxies', { lines }));
  const files = async () => { const paths = await open({ multiple: true, filters: [{ name: 'WireGuard', extensions: ['conf'] }] }); if (paths) bring(() => call('import_wireguard', { paths })); };
  return (
    <Dialog title={t('Adicionar proxies')} onClose={() => !busy && onClose()} footer={<><Button icon={<FolderOpen size={15} />} disabled={busy} onClick={files}>{t('Arquivos WireGuard…')}</Button><span className="grow" /><Button disabled={busy} onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!count || busy} onClick={add}>{busy ? t('Adicionando') : count > 1 ? t('Adicionar e testar {n}', { n: count }) : t('Adicionar e testar')}</Button></>}>
      <Field label={t('Um por linha')} hint={t('Sem esquema, o tipo é HTTP. Para SOCKS5, comece com socks5://. O link que troca o IP de um proxy móvel vai no fim, entre colchetes. Uma configuração WireGuard também pode ser colada inteira aqui.')}><textarea autoFocus rows={9} spellCheck={false} className="mono" value={lines} onChange={(e) => setLines(e.target.value)} placeholder={t('host:porta:usuario:senha\nusuario:senha@host:porta\nsocks5://usuario:senha@host:porta\nhost:porta:usuario:senha[https://fornecedor.com/trocar-ip]')} /></Field>
    </Dialog>
  );
}

function Edit({ proxy, onClose }: { proxy: Proxy; onClose: () => void }) {
  const { attempt } = useApp();
  const [p, setP] = useState(proxy);
  const set = (x: Partial<Proxy>) => setP({ ...p, ...x });
  const submit = async () => { if (await attempt(() => call('save_proxy', { proxy: p }), t('Proxy salvo'))) onClose(); };
  return (
    <Dialog title={t('Editar proxy')} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" onClick={submit}>{t('Salvar')}</Button></>}>
      {p.kind === 'wireguard' ? <>
        <Field label={t('Nome')}><input value={p.name} onChange={(e) => set({ name: e.target.value })} /></Field>
        <Field label={t('Configuração')} hint={t('O túnel vale só para os navegadores que o usam; o resto do computador continua na conexão normal. A chave fica cifrada neste computador.')}><textarea rows={11} className="mono" spellCheck={false} value={p.password} onChange={(e) => set({ password: e.target.value })} /></Field>
      </> : <><div className="cols">
        <Field label={t('Nome')}><input value={p.name} onChange={(e) => set({ name: e.target.value })} /></Field>
        <Field label={t('Tipo')}><select value={p.kind} onChange={(e) => set({ kind: e.target.value as Proxy['kind'] })}><option value="http">HTTP</option><option value="socks5">SOCKS5</option></select></Field>
        <Field label={t('Host')}><input value={p.host} onChange={(e) => set({ host: e.target.value.trim() })} /></Field>
        <Field label={t('Porta')}><NumberInput whole min={1} max={65535} value={p.port} onChange={(port) => set({ port })} /></Field>
        <Field label={t('Usuário')}><input autoComplete="off" value={p.username} onChange={(e) => set({ username: e.target.value })} /></Field>
        <Field label={t('Senha')}><input type="password" autoComplete="off" value={p.password} onChange={(e) => set({ password: e.target.value })} /></Field>
      </div>
      <Field label={t('Link de troca de IP')} hint={t('Só para proxies móveis. O fornecedor informa um endereço que, ao ser aberto, troca o IP.')}><input type="url" spellCheck={false} value={p.changeUrl} placeholder="https://" onChange={(e) => set({ changeUrl: e.target.value })} /></Field></>}
    </Dialog>
  );
}
