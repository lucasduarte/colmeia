import { open } from '@tauri-apps/plugin-dialog';
import { FolderOpen, PackageOpen, RefreshCw, Trash2, Users } from 'lucide-react';
import { useState } from 'react';
import { ExtensionIcon, hasExtension } from '../ExtensionIcon';
import { plural, t } from '../lang';
import { call, useApp } from '../store';
import type { Extension } from '../types';
import { Button, Confirm, Dialog, Empty, IconButton, plain, Toggle } from '../ui';

export function Extensions() {
  const { data, attempt, notify, installing: busy, setInstalling: setBusy, choosing, setChoosing } = useApp();
  const [link, setLink] = useState('');
  const [removing, setRemoving] = useState<Extension | null>(null);
  const add = async (source: string, id = 'new') => {
    setBusy(id);
    const ok = await attempt(async () => {
      const e = await call<Extension>('add_extension', { source }), again = data.extensions.some((x) => x.id === e.id);
      if (!again && !e.allProfiles) setChoosing(e); // ela não entra sozinha em nenhum
      notify(true, again ? t('Extensão atualizada') : e.allProfiles ? t('Extensão instalada em todos os perfis; entra na próxima abertura') : t('Extensão instalada; escolha os perfis em Extensões'));
    });
    setBusy('');
    if (ok && id === 'new') setLink('');
  };
  const pick = async (directory: boolean) => {
    const path = await open({ directory, filters: directory ? undefined : [{ name: t('Extensão'), extensions: ['crx', 'xpi', 'zip'] }] });
    if (typeof path === 'string') add(path);
  };
  const live = data.profiles.filter((p) => !p.deletedAt);
  const uses = (e: Extension) => {
    const n = live.filter((p) => hasExtension(e, p)).length;
    return n === 0 ? t('Nenhum perfil') : n === live.length ? t('Todos os perfis') : plural(live.length, '{some} de {n} perfil', '{some} de {n} perfis', { some: n });
  };
  return (
    <>
      <header className="page-head"><h1>{t('Extensões')}</h1></header>
      <form className="card row" onSubmit={(e) => { e.preventDefault(); add(link); }}>
        <input aria-label={t('Link da extensão')} placeholder={t('Cole o link da loja do Chrome ou do Firefox')} value={link} onChange={(e) => setLink(e.target.value)} />
        <button className="btn primary" type="submit" disabled={!link.trim() || !!busy}>{busy === 'new' ? t('Instalando') : t('Instalar')}</button>
        <Button icon={<PackageOpen size={16} />} disabled={!!busy} onClick={() => pick(false)}>{t('Arquivo…')}</Button>
        <Button icon={<FolderOpen size={16} />} disabled={!!busy} onClick={() => pick(true)}>{t('Pasta…')}</Button>
      </form>
      {data.engines.some((e) => e.kind === 'firefox') && <p className="note">{t('O Firefox aceita as da loja dele e a maioria das do Chrome. Se recusar alguma, o perfil abre sem ela e o app avisa.')}</p>}
      {data.extensions.length === 0 ? <Empty title={t('Nenhuma extensão')}><p>{t('Instale uma vez aqui e escolha em quais perfis ela fica ligada.')}</p></Empty> : (
        <ul className="list big">{data.extensions.map((e) => (
          <li key={e.id}>
            <ExtensionIcon e={e} />
            <span className="grow clip"><b>{e.name}</b> <span className="dim">{e.version}</span>{e.firefoxOnly && <> <span className="tag">{t('só no Firefox')}</span></>}{e.controlsProxy && <> <span className="tag" title={t('Ela tem permissão para mudar o proxy do navegador')}>{t('pode trocar o proxy')}</span></>}<small>{e.description}</small></span>
            <Button icon={<Users size={16} />} title={t('Escolher em quais perfis {name} fica ligada', { name: e.name })} onClick={() => setChoosing(e)}>{uses(e)}</Button>
            {e.storeId && <IconButton label={t('Atualizar {name}', { name: e.name })} disabled={!!busy} onClick={() => add(e.storeId!, e.id)}><RefreshCw size={16} className={busy === e.id ? 'spin' : ''} /></IconButton>}
            <IconButton label={t('Remover {name}', { name: e.name })} onClick={() => setRemoving(e)}><Trash2 size={16} /></IconButton>
          </li>
        ))}</ul>
      )}
      {choosing && <Choose e={choosing} onClose={() => setChoosing(null)} />}
      {removing && <Confirm title={t('Remover {name}?', { name: removing.name })} action={t('Remover extensão')} onClose={() => setRemoving(null)} onConfirm={() => attempt(() => call('delete_extension', { id: removing.id }), t('Extensão removida'))}><p>{t('Ela sai de todos os perfis na próxima abertura.')}</p></Confirm>}
    </>
  );
}

/** Em quais perfis a extensão fica ligada. */
function Choose({ e, onClose }: { e: Extension; onClose: () => void }) {
  const { data, sessions, attempt } = useApp();
  const live = data.profiles.filter((p) => !p.deletedAt);
  const [on, setOn] = useState(() => live.filter((p) => hasExtension(e, p)).map((p) => p.id));
  const [later, setLater] = useState(e.allProfiles);
  const [search, setSearch] = useState('');
  const [group, setGroup] = useState('');
  const text = plain(search.trim());
  const shown = live.filter((p) => (!text || plain(p.name).includes(text)) && (!group || p.groupId === group));
  const every = shown.length > 0 && shown.every((p) => on.includes(p.id));
  const flip = (ids: string[], v: boolean) => setOn((l) => (v ? [...new Set([...l, ...ids])] : l.filter((x) => !ids.includes(x))));
  const changed = live.filter((p) => on.includes(p.id) !== hasExtension(e, p)), open = changed.filter((p) => sessions.running.some((r) => r.profileId === p.id)).length;
  const risky = e.controlsProxy ? live.filter((p) => p.proxyId && on.includes(p.id)).length : 0;
  const save = async () => { if (await attempt(() => call('save_extension', { id: e.id, allProfiles: later, profiles: on }), t('Perfis da extensão atualizados'))) onClose(); };
  return (
    <Dialog title={t('Perfis com {name}', { name: e.name })} onClose={onClose} footer={<><span className="note">{plural(on.length, 'perfil escolhido', 'perfis escolhidos')}</span><span className="grow" /><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" onClick={save}>{t('Salvar')}</Button></>}>
      <div className="row">
        <input type="search" aria-label={t('Buscar perfil')} placeholder={t('Buscar perfil')} value={search} onChange={(x) => setSearch(x.target.value)} />
        {data.groups.length > 0 && <select aria-label={t('Grupo')} value={group} onChange={(x) => setGroup(x.target.value)}><option value="">{t('Todos os grupos')}</option>{data.groups.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}</select>}
      </div>
      {shown.length === 0 ? <p className="dim">{t('Nenhum perfil com esse filtro.')}</p> : <div className="kit-list">
        <label className="check"><input type="checkbox" checked={every} ref={(x) => { if (x) x.indeterminate = !every && shown.some((p) => on.includes(p.id)); }} onChange={() => { flip(shown.map((p) => p.id), !every); if (shown.length === live.length) setLater(!every); }} /><b>{shown.length < live.length ? t('Todos os que aparecem aqui') : t('Todos')}</b></label>
        {shown.map((p) => <label key={p.id} className="check"><input type="checkbox" checked={on.includes(p.id)} onChange={(x) => flip([p.id], x.target.checked)} /><i className="hex on" style={{ '--c': p.color } as React.CSSProperties} /><span className="clip">{p.name}</span></label>)}
      </div>}
      <Toggle label={t('Ligar também nos perfis que eu criar depois')} hint={e.controlsProxy ? t('Menos nos que tiverem proxy: nesses, só se você marcar.') : undefined} checked={later} onChange={setLater} />
      {risky > 0 && <p className="alert">{risky === 1 ? t('Esta extensão pode mudar o proxy do navegador. Um dos perfis marcados tem proxy, e ela pode fazer a navegação sair por outro endereço.') : t('Esta extensão pode mudar o proxy do navegador. {n} dos perfis marcados têm proxy, e ela pode fazer a navegação sair por outro endereço.', { n: risky })}</p>}
      {open > 0 && <p className="note">{plural(open, '{n} perfil está aberto e muda quando você fechar e abrir de novo.', '{n} perfis estão abertos e mudam quando você fechar e abrir de novo.')}</p>}
    </Dialog>
  );
}
