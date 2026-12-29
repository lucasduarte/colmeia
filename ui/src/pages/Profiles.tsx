import { open as pickFile, save } from '@tauri-apps/plugin-dialog';
import { ArrowDownAZ, Bell, CircleDot, Copy, FileSpreadsheet, FolderPlus, GripVertical, LayoutGrid, Lock, Pencil, Play, Plus, RotateCcw, Square, Star, Trash2, VolumeX } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Avatar } from '../Avatar';
import { ColorField } from '../ColorField';
import { EcoDialog, EcoTag } from '../Eco';
import { HideButton } from '../Hide';
import { KitBar, KitDialog } from '../Kits';
import { gap, hourStyle, lang, list, locale, plural, sentences, split, stop, t } from '../lang';
import { engineFor } from '../engine';
import { draw, IdentityFields, LocationFields } from '../FingerprintFields';
import { few, FINGERPRINT, isDue, marked, NO_FILTER, ownSignature, toCreate, unfinished, visible } from '../profiles';
import { rich } from '../rich';
import { LocalTag } from '../Local';
import { call, useApp } from '../store';
import type { Fingerprint, Group, NewIdentity, Profile, Proxy, Status } from '../types';
import { ago, Button, Confirm, Dialog, Empty, engineName, Field, IconButton, Keep, NumberInput, PickAll, Unread, useLeave } from '../ui';
import { saveBackup } from './Backup';
import { ProfileEditor } from './ProfileEditor';

export const proxyLabel = (p?: Proxy) => {
  if (!p) return t('Sem proxy');
  if (!p.lastCheck) return p.name;
  return p.lastCheck.ok ? `${p.lastCheck.countryCode} · ${p.lastCheck.ip}` : t('{name} · falhou', { name: p.name });
};

type Dialogs = 'new' | 'color' | 'eco' | 'groups' | 'statuses' | 'tags' | 'proxies' | 'trash' | 'purge' | 'import' | 'kit' | 'identity';

export function Profiles({ start }: { start?: string }) {
  const { data, sessions, attempt, notify, open: openProfiles } = useApp();
  const [filter, setFilter] = useState(NO_FILTER);
  const [trash, setTrash] = useState(false);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [editing, setEditing] = useState<Profile | null>(null);
  const [reminding, setReminding] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Dialogs | null>((start as Dialogs) ?? null);
  const [dragged, setDragged] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const narrow = (x: Partial<typeof NO_FILTER>) => setFilter((f) => ({ ...f, ...x }));

  const active = useMemo(() => data.profiles.filter((p) => !p.deletedAt), [data.profiles]);
  const tags = useMemo(() => [...new Set(active.flatMap((p) => p.tags))].sort((a, b) => a.localeCompare(b, locale())), [active]);
  const deleted = data.profiles.length - active.length;
  const shown = useMemo(() => visible(data.profiles, filter, trash), [data.profiles, filter, trash]);

  const running = new Map(sessions.running.map((r) => [r.profileId, r]));
  const opening = new Set(sessions.opening);
  const closing = new Set(sessions.closing);
  const ids = marked(shown, picked);
  const some = ids.length > 0;

  const open = (list: string[], grid = false) => openProfiles(list, grid ? { arrange: { mode: 'grid', monitors: [], columns: 0, gap: data.settings.windowGap } } : {});
  const openQuiet = (options: { headless?: boolean; light?: boolean }) => {
    const seen = shown.filter((p) => ids.includes(p.id) && running.get(p.id)?.headless === false);
    if (seen.length) notify(false, t('Já abertos com janela: {names}. Feche antes para abrir sem ela.', { names: list(seen.map((p) => p.name)) }));
    const rest = ids.filter((i) => !seen.some((p) => p.id === i));
    if (rest.length) openProfiles(rest, options);
  };
  const close = (list: string[]) => attempt(() => call('close_profiles', { ids: list }));
  const patch = (p: Partial<Profile>, list = ids, ok: string | undefined = plural(list.length, 'perfil alterado', 'perfis alterados')) => attempt(() => call('patch_profiles', { ids: list, patch: p }), ok);
  const toggle = (id: string) => setPicked((s) => { const n = new Set(s); if (!n.delete(id)) n.add(id); return n; });

  const drop = (target: string) => {
    if (dragged && dragged !== target) {
      const order = active.map((p) => p.id).filter((id) => id !== dragged);
      const forward = active.findIndex((p) => p.id === dragged) < active.findIndex((p) => p.id === target);
      order.splice(order.indexOf(target) + (forward ? 1 : 0), 0, dragged);
      attempt(() => call('reorder', { ids: order }));
    }
    setDragged(null); setOver(null);
  };

  const exportPicked = () => attempt(async () => {
    if (!data.settings.backupPassword) throw t('Defina antes a senha de backup, na página Backup.');
    const dest = await save({ defaultPath: `${t('perfis')}.colmeia`, filters: [{ name: t('Backup da Colmeia'), extensions: ['colmeia'] }] });
    if (!dest) return;
    notify(true, await saveBackup(dest, ids));
  });
  const MORE: Record<string, [string, () => unknown]> = {
    tags: [t('Etiquetas…'), () => setDialog('tags')],
    color: [t('Cor…'), () => setDialog('color')],
    eco: [t('Modo eco…'), () => setDialog('eco')],
    proxies: [t('Proxies…'), () => setDialog('proxies')],
    identity: [t('Identidade nova…'), () => setDialog('identity')],
    star: [t('Favoritar'), () => patch({ favorite: true })],
    unstar: [t('Tirar dos favoritos'), () => patch({ favorite: false })],
    headless: [t('Abrir sem janela'), () => openQuiet({ headless: true })],
    ...(data.light && { light: [t('Abrir no motor leve'), () => openQuiet({ light: true })] }),
    mute: [t('Silenciar'), () => attempt(() => call('mute_profiles', { ids, muted: true }), t('Perfis sem som'))],
    unmute: [t('Devolver o som'), () => attempt(() => call('mute_profiles', { ids, muted: false }), t('O som voltou'))],
    ...(ids.some((i) => running.has(i)) && {
      hide: [t('Esconder as janelas'), () => attempt(() => call('hide_profiles', { ids, hidden: true }))],
      unhide: [t('Trazer as janelas de volta'), () => attempt(() => call('hide_profiles', { ids, hidden: false }))],
    }),
    kit: [t('Salvar conjunto…'), () => setDialog('kit')],
    export: [t('Exportar…'), exportPicked],
  };
  const reminder = data.profiles.find((p) => p.id === reminding);

  return (
    <>
      <header className="page-head">
        <h1>{trash ? t('Lixeira') : t('Perfis')}</h1>
        <input type="search" placeholder={t('Buscar')} aria-label={t('Buscar perfis por nome, anotação, etiqueta ou conta')} value={filter.query} onChange={(e) => narrow({ query: e.target.value })} />
        <select aria-label={t('Filtrar por grupo')} value={filter.group} onChange={(e) => narrow({ group: e.target.value })}>
          <option value="">{t('Grupo: todos')}</option><option value="-">{t('Sem grupo')}</option>
          {data.groups.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}
        </select>
        <select aria-label={t('Filtrar por status')} value={filter.status} onChange={(e) => narrow({ status: e.target.value })}>
          <option value="">{t('Status: todos')}</option><option value="-">{t('Sem status')}</option>
          {data.statuses.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}
        </select>
        {tags.length > 0 && <select aria-label={t('Filtrar por etiqueta')} value={filter.tag} onChange={(e) => narrow({ tag: e.target.value })}>
          <option value="">{t('Etiqueta: todas')}</option>{tags.map((t) => <option key={t}>{t}</option>)}
        </select>}
        <IconButton label={t('Só favoritos')} aria-pressed={filter.favorite} onClick={() => narrow({ favorite: !filter.favorite })}><Star size={17} /></IconButton>
        <span className="grow" />
        {trash && <Button icon={<RotateCcw size={16} />} onClick={() => { setTrash(false); setPicked(new Set()); }}>{t('Voltar aos perfis')}</Button>}
        {!trash && <>
          <IconButton label={t('Ordenar por nome')} onClick={() => attempt(() => call('reorder', { ids: [...active].sort((a, b) => a.name.localeCompare(b.name, locale(), { numeric: true })).map((p) => p.id) }))}><ArrowDownAZ size={18} /></IconButton>
          <IconButton label={t('Gerenciar grupos')} onClick={() => setDialog('groups')}><FolderPlus size={18} /></IconButton>
          <IconButton label={t('Gerenciar status')} onClick={() => setDialog('statuses')}><CircleDot size={18} /></IconButton>
          <IconButton label={t('Criar perfis por planilha')} onClick={() => setDialog('import')}><FileSpreadsheet size={18} /></IconButton>
          {deleted > 0 && <IconButton label={t('Lixeira ({n})', { n: deleted })} onClick={() => { setTrash(true); setPicked(new Set()); }}><Trash2 size={18} /></IconButton>}
          <Button kind="primary" icon={<Plus size={16} />} onClick={() => setDialog('new')}>{t('Novo perfil')}</Button>
        </>}
      </header>
      {!trash && <KitBar />}

      {some && (
        <div className="bulk" role="toolbar" aria-label={t('Ações nos perfis selecionados')}>
          <b>{plural(ids.length, 'selecionado', 'selecionados')}</b>
          {trash ? <>
            <Button icon={<RotateCcw size={15} />} onClick={() => attempt(() => call('trash', { ids, deleted: false }), t('Perfis restaurados'))}>{t('Restaurar')}</Button>
            <Button kind="danger" onClick={() => setDialog('purge')}>{t('Apagar de vez')}</Button>
          </> : <>
            <Button icon={<Play size={15} />} onClick={() => open(ids)}>{t('Abrir')}</Button>
            <Button icon={<LayoutGrid size={15} />} onClick={() => open(ids, true)}>{t('Abrir em grade')}</Button>
            <Button icon={<Square size={14} />} disabled={!opening.size && !ids.some((i) => running.has(i))} title={t('Também cancela os que ainda estão na fila para abrir')} onClick={() => close(ids)}>{t('Fechar')}</Button>
            <select aria-label={t('Mover para grupo')} value="" onChange={(e) => patch({ groupId: e.target.value === '-' ? null : e.target.value })}>
              <option value="" disabled>{t('Grupo…')}</option><option value="-">{t('Sem grupo')}</option>
              {data.groups.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}
            </select>
            <select aria-label={t('Mudar status')} value="" onChange={(e) => patch({ statusId: e.target.value === '-' ? null : e.target.value })}>
              <option value="" disabled>{t('Status…')}</option><option value="-">{t('Sem status')}</option>
              {data.statuses.map((g) => <option key={g.id} value={g.id}>{g.name}</option>)}
            </select>
            <select aria-label={t('Trocar motor')} value="" onChange={(e) => patch({ engineId: e.target.value === '-' ? null : e.target.value })}>
              <option value="" disabled>{t('Motor…')}</option><option value="-">{t('Padrão')}</option>
              {data.engines.map((g) => <option key={g.id} value={g.id}>{engineName(g)}</option>)}
            </select>
            <select aria-label={t('Mais ações')} value="" onChange={(e) => MORE[e.target.value][1]()}>
              <option value="" disabled>{t('Mais…')}</option>
              {Object.entries(MORE).map(([k, [label]]) => <option key={k} value={k}>{label}</option>)}
            </select>
            <Button kind="ghost" icon={<Trash2 size={15} />} onClick={() => setDialog('trash')}>{t('Lixeira')}</Button>
          </>}
        </div>
      )}

      {shown.length === 0 ? (
        (trash ? deleted : active.length) > 0 ? <Empty title={t('Nenhum perfil com esse filtro')}><Button onClick={() => setFilter(NO_FILTER)}>{t('Limpar filtro')}</Button></Empty>
          : trash ? <Empty title={t('A lixeira está vazia')} />
            : <Empty title={t('Crie seu primeiro perfil')}><p>{t('Cada perfil é um navegador separado, com cookies, proxy, extensões e identidade próprios.')}</p><div className="row"><Button kind="primary" icon={<Plus size={16} />} onClick={() => setDialog('new')}>{t('Novo perfil')}</Button><Button icon={<FileSpreadsheet size={16} />} onClick={() => setDialog('import')}>{t('Criar por planilha')}</Button></div></Empty>
      ) : (
        <div className="table-wrap">
          <table>
            <thead><tr>
              <th className="tight"><PickAll all={shown.map((p) => p.id)} picked={ids} onChange={setPicked} /></th>
              <th>{t('Perfil')}</th><th>{t('Grupo')}</th><th>{t('Status')}</th><th>{t('Motor')}</th><th>{t('Saída')}</th><th className="last-use">{t('Último uso')}</th><th className="tight"><span className="sr">{t('Ações')}</span></th>
            </tr></thead>
            <tbody>
              {shown.map((p) => <Keep key={p.id} on={[p, data, sessions, trash, dragged, over === p.id, picked.has(p.id)]} draw={() => {
                const proxy = data.proxies.find((x) => x.id === p.proxyId);
                const engine = engineFor(data, p.engineId);
                const session = running.get(p.id);
                const status = data.statuses.find((x) => x.id === p.statusId);
                return (
                  <tr className={over === p.id ? 'drop' : ''} aria-selected={picked.has(p.id)}
                    onDragOver={(e) => { if (dragged) { e.preventDefault(); setOver(p.id); } }} onDrop={() => drop(p.id)}>
                    <td className="tight pick">
                      {!trash && <span className="grip" draggable onDragStart={() => setDragged(p.id)} onDragEnd={() => { setDragged(null); setOver(null); }} title={t('Arraste para mudar a ordem')}><GripVertical size={14} /></span>}
                      <input type="checkbox" aria-label={t('Selecionar {name}', { name: p.name })} checked={picked.has(p.id)} onChange={() => toggle(p.id)} />
                    </td>
                    <td><span className="name">
                      <Avatar p={p} size={28} off={!session} />
                      <span>
                        <span className="title"><b title={p.name}>{p.name}</b>
                          {p.lock && <Lock size={13} aria-label={t('Tem senha')} className="dim" />}
                          {p.mute && <VolumeX size={14} aria-label={t('Sem som')} className="dim" />}
                          <LocalTag p={p} />
                          {session && <Unread pages={session.pages} />}
                          <EcoTag p={p} tabs={session?.pages} />
                          {p.reminder && <button type="button" className={isDue(p.reminder) ? 'bell due' : 'bell'} aria-label={t('Lembrete de {name}', { name: p.name })} title={`${when(p.reminder.againAt ?? p.reminder.at)} ${p.reminder.text}`} onClick={() => setReminding(p.id)}><Bell size={13} /></button>}
                          {p.tags.map((tag) => <button key={tag} type="button" className="chip" title={t('Filtrar por esta etiqueta')} onClick={() => narrow({ tag })}>{tag}</button>)}
                        </span>
                        {p.notes && <small title={p.notes}>{p.notes.split('\n')[0]}</small>}
                      </span>
                    </span></td>
                    <td>{data.groups.find((g) => g.id === p.groupId)?.name ?? <span className="dim">—</span>}</td>
                    <td><select className="status" style={{ '--c': status?.color ?? 'transparent' } as React.CSSProperties} disabled={trash} aria-label={t('Status de {name}', { name: p.name })} value={p.statusId ?? ''} onChange={(e) => patch({ statusId: e.target.value || null }, [p.id], '')}>
                      <option value="">—</option>{data.statuses.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
                    </select></td>
                    <td className={p.engineId ? '' : 'dim'} title={p.engineId ? undefined : t('Motor padrão')}>{engine ? engineName(engine) : <span className="warn">{t('Não instalado')}</span>}</td>
                    <td className={proxy?.lastCheck && !proxy.lastCheck.ok ? 'warn' : proxy ? '' : 'dim'}>{proxyLabel(proxy)}</td>
                    <td className="dim last-use">{session ? (session.headless ? t('sem janela') : session.hidden ? t('escondido') : t('aberto')) : closing.has(p.id) ? t('fechando') : ago(p.lastOpenedAt)}</td>
                    <td className="tight actions">
                      {!trash && <>
                        <IconButton label={p.favorite ? t('Tirar {name} dos favoritos', { name: p.name }) : t('Favoritar {name}', { name: p.name })} className={p.favorite ? 'icon-btn star' : 'icon-btn'} onClick={() => patch({ favorite: !p.favorite }, [p.id], '')}><Star size={16} fill={p.favorite ? 'currentColor' : 'none'} /></IconButton>
                        <IconButton label={t('Editar {name}', { name: p.name })} onClick={() => setEditing(p)}><Pencil size={16} /></IconButton>
                        <IconButton label={t('Duplicar configuração de {name}', { name: p.name })} onClick={() => attempt(() => call('create_profiles', { template: { ...p, name: t('{name} (cópia)', { name: p.name }), color: '', account: {}, reminder: null }, count: 1 }), t('Configuração duplicada; conta, cookies e dados não são copiados'))}><Copy size={16} /></IconButton>
                        {session && <HideButton p={p} s={session} />}
                        {session ? <Button icon={<Square size={13} />} onClick={() => close([p.id])}>{t('Fechar')}</Button>
                          : <Button kind="primary" disabled={opening.has(p.id)} icon={<Play size={14} />} onClick={() => open([p.id])}>{opening.has(p.id) ? t('Abrindo') : t('Abrir')}</Button>}
                      </>}
                    </td>
                  </tr>
                );
              }} />)}
            </tbody>
          </table>
        </div>
      )}

      {editing && <ProfileEditor profile={data.profiles.find((p) => p.id === editing.id) ?? editing} isOpen={running.has(editing.id)} onClose={() => setEditing(null)} />}
      {reminder?.reminder && <ReminderDialog profile={reminder} onClose={() => setReminding(null)} />}
      {dialog === 'new' && <NewProfiles group={filter.group && filter.group !== '-' ? filter.group : null} onClose={() => setDialog(null)} />}
      {dialog === 'kit' && <KitDialog ids={ids} onClose={() => setDialog(null)} />}
      {dialog === 'import' && <ImportProfiles onClose={() => setDialog(null)} />}
      {dialog === 'groups' && <Labels kind="group" onClose={() => setDialog(null)} />}
      {dialog === 'statuses' && <Labels kind="status" onClose={() => setDialog(null)} />}
      {dialog === 'tags' && <Tags ids={ids} known={tags} onClose={() => setDialog(null)} />}
      {dialog === 'color' && <Recolor first={ids.length === 1 ? data.profiles.find((p) => p.id === ids[0])?.color : ''} many={ids.length > 1} onClose={() => setDialog(null)} onSave={(color) => color ? patch({ color }) : attempt(() => call('recolor', { ids }), plural(ids.length, 'perfil alterado', 'perfis alterados'))} />}
      {dialog === 'eco' && <EcoDialog profiles={data.profiles.filter((p) => ids.includes(p.id))} onClose={() => setDialog(null)} />}
      {dialog === 'proxies' && <Distribute ids={ids} onClose={() => setDialog(null)} />}
      {dialog === 'identity' && <Confirm title={plural(ids.length, 'Gerar identidade nova para {n} perfil?', 'Gerar identidade nova para {n} perfis?')} action={t('Gerar')} onClose={() => setDialog(null)}
        onConfirm={() => attempt(() => call('renew_identities', { ids }), ids.some((id) => running.has(id)) ? plural(ids.length, '{n} identidade gerada; nos abertos, vale na próxima abertura', '{n} identidades geradas; nos abertos, vale na próxima abertura') : plural(ids.length, 'identidade gerada', 'identidades geradas'))}>
        <p>{ids.length > 1 ? t('Cada um passa a parecer outro computador: outros núcleos, memória, placa de vídeo e assinatura de imagem e áudio. Localização e user agent ficam como estão.') : t('Ele passa a parecer outro computador: outros núcleos, memória, placa de vídeo e assinatura de imagem e áudio. Localização e user agent ficam como estão.')}{data.profiles.some((p) => ids.includes(p.id) && engineFor(data, p.engineId)?.kind === 'firefox') && `${gap()}${t('No Firefox, só os núcleos mudam.')}`}</p>
        <p>{ids.length > 1 ? t('Sites em que eles já entraram podem pedir login de novo. A identidade atual não volta.') : t('Sites em que ele já entrou podem pedir login de novo. A identidade atual não volta.')}</p>
      </Confirm>}
      {dialog === 'trash' && <Confirm title={ids.length === 1 ? t('Mover {name} para a lixeira?', { name: data.profiles.find((p) => p.id === ids[0])!.name }) : plural(ids.length, 'Mover {n} perfil para a lixeira?', 'Mover {n} perfis para a lixeira?')} action={t('Mover para a lixeira')} onClose={() => setDialog(null)}
        onConfirm={async () => { if (await attempt(() => call('trash', { ids, deleted: true }), ids.length === 1 ? t('Movido para a lixeira') : t('Movidos para a lixeira'))) setPicked(new Set()); }}>
        <p>{ids.length > 1 && `${few(shown.filter((p) => picked.has(p.id)).map((p) => p.name))}${stop()}${gap()}`}{t('Os dados continuam guardados, e dá para restaurar pela lixeira.')}</p>
      </Confirm>}
      {dialog === 'purge' && <Confirm title={plural(ids.length, 'Apagar {n} perfil de vez?', 'Apagar {n} perfis de vez?')} action={t('Apagar de vez')} onClose={() => setDialog(null)} onConfirm={() => attempt(() => call('purge', { ids }), t('Perfis apagados'))}>
        <p>{t('Cookies, logins, dados e a pasta de downloads desses perfis serão apagados do disco. Não dá para desfazer.')}</p>
      </Confirm>}
    </>
  );
}

const when = (at: string) => new Date(at).toLocaleString(locale(), { day: '2-digit', month: '2-digit', year: lang() === 'zh' ? 'numeric' : '2-digit', hour: hourStyle(), minute: '2-digit' });

function ReminderDialog({ profile, onClose }: { profile: Profile; onClose: () => void }) {
  const { attempt } = useApp();
  const r = profile.reminder!;
  const answer = async (hours: number | null, ok: string) => { if (await attempt(() => call('finish_reminder', { id: profile.id, hours }), ok)) onClose(); };
  return (
    <Dialog title={t('Lembrete de {name}', { name: profile.name })} onClose={onClose} footer={<><Button onClick={() => answer(1, t('Aviso adiado por 1 hora'))}>{t('Adiar 1 hora')}</Button><Button onClick={() => answer(24, t('Aviso adiado para amanhã'))}>{t('Adiar 1 dia')}</Button><Button kind="primary" onClick={() => answer(null, r.everyDays ? t('Feito; o próximo já está marcado') : t('Lembrete concluído'))}>{t('Feito')}</Button></>}>
      <p>{r.text || t('Sem texto.')}</p>
      <p className="note">{r.everyDays === 1 ? t('Marcado para {when}, todo dia.', { when: when(r.at) }) : r.everyDays > 1 ? plural(r.everyDays, 'Marcado para {when}, a cada {n} dia.', 'Marcado para {when}, a cada {n} dias.', { when: when(r.at) }) : t('Marcado para {when}.', { when: when(r.at) })}{r.againAt && `${gap()}${t('Adiado para {when}.', { when: when(r.againAt) })}`}</p>
    </Dialog>
  );
}

const NEW_TABS = { Geral: t('Geral'), Localização: t('Localização'), Identidade: t('Identidade') } as const;

function NewProfiles({ group, onClose }: { group: string | null; onClose: () => void }) {
  const { data, attempt, notify } = useApp();
  const [f, set] = useState({ name: '', count: 1, engineId: '', proxyId: '', groupId: group ?? '', url: '', color: '' });
  const [tab, setTab] = useState<keyof typeof NEW_TABS>('Geral');
  const [how, setHow] = useState<NewIdentity>('auto');
  const [fp, setAll] = useState(FINGERPRINT);
  const setFp = (x: Partial<Fingerprint>) => setAll((now) => ({ ...now, ...x }));
  const [busy, setBusy] = useState(false);
  const many = f.count > 1;
  const standard = engineFor(data, null), engine = engineFor(data, f.engineId || null), firefox = engine?.kind === 'firefox';
  const fingerprint = toCreate(how, fp);
  const [close, leaving] = useLeave(how !== 'auto' || JSON.stringify(fingerprint) !== JSON.stringify(FINGERPRINT), t('O perfil ainda não foi criado.'), onClose);
  // A primeira vez começa por um sorteio, para a pessoa ver uma identidade pronta em vez de campos vazios.
  const choose = (to: NewIdentity) => attempt(async () => { if (to === 'given' && !fp.seed) { const drawn = await draw(fp); setFp(drawn); } setHow(to); });
  // Também na aba do lugar, que acompanha o proxy. Lá, sem ele, os campos caem ao lado da opção errada.
  const proxy = <Field label={t('Proxy')} hint={many ? t('Para dar um proxy a cada perfil, crie sem proxy e use Mais… > Proxies… com eles selecionados.') : undefined}><select value={f.proxyId} onChange={(e) => set({ ...f, proxyId: e.target.value })}><option value="">{t('Sem proxy')}</option>{data.proxies.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}</select></Field>;
  const create = async () => {
    const left = unfinished({ reminder: null, fingerprint }, '');
    if (left) { setTab('Localização'); return notify(false, left[1]); }
    setBusy(true);
    const template = {
      name: f.name, color: f.color, engineId: f.engineId || null, proxyId: f.proxyId || null, groupId: f.groupId || null,
      startUrls: f.url.trim() ? [f.url.trim()] : [], fingerprint,
    };
    const ok = await attempt(() => call('create_profiles', { template, count: f.count, identity: how }), many ? plural(f.count, 'perfil criado', 'perfis criados') : t('Perfil criado'));
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog size="wide" title={t('Novo perfil')} onClose={() => !busy && close()} footer={<><Button disabled={busy} onClick={close}>{t('Cancelar')}</Button><Button kind="primary" disabled={busy} onClick={create}>{busy ? t('Criando') : many ? plural(f.count, 'Criar {n} perfil', 'Criar {n} perfis') : t('Criar perfil')}</Button></>}>
      <div className="tabs" role="tablist">{(Object.keys(NEW_TABS) as (keyof typeof NEW_TABS)[]).map((k) => <button key={k} type="button" role="tab" aria-selected={k === tab} onClick={() => setTab(k)}>{NEW_TABS[k]}</button>)}</div>
      <form className="stack" onSubmit={(e) => { e.preventDefault(); if (!busy) create(); }}>
      {tab === 'Geral' && <><div className="cols">
        <Field label={t('Nome')} hint={many ? list([1, '2…'].map((n) => `${f.name || t('Perfil')} ${n}`)) : undefined}><input autoFocus value={f.name} placeholder={t('Perfil')} onChange={(e) => set({ ...f, name: e.target.value })} /></Field>
        <Field label={t('Quantidade')}><NumberInput whole min={1} max={500} value={f.count} onChange={(count) => set({ ...f, count })} /></Field>
        <Field label={t('Motor')}><select value={f.engineId} onChange={(e) => set({ ...f, engineId: e.target.value })}><option value="">{standard ? t('Padrão ({engine})', { engine: engineName(standard) }) : t('Padrão')}</option>{data.engines.map((x) => <option key={x.id} value={x.id}>{engineName(x)}</option>)}</select></Field>
        <Field label={t('Grupo')}><select value={f.groupId} onChange={(e) => set({ ...f, groupId: e.target.value })}><option value="">{t('Sem grupo')}</option>{data.groups.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}</select></Field>
        {proxy}
        <Field label={t('Página inicial')} hint={t('Abre na primeira vez. Depois, o perfil continua nas abas em que parou.')}><input value={f.url} placeholder={t('site.com')} onChange={(e) => set({ ...f, url: e.target.value })} /></Field>
      </div>
      <ColorField auto={many ? t('Automática: uma diferente para cada um') : t('Automática: diferente das outras')} value={f.color} onChange={(color) => set({ ...f, color })} />
      <p className="note">{t('Sem mexer nas outras abas, cada perfil recebe uma identidade própria (fingerprint), e fuso, idioma e localização acompanham o proxy.')}</p></>}
      {tab === 'Localização' && <div className="cols">{proxy}<LocationFields fp={fp} setFp={setFp} /></div>}
      {tab === 'Identidade' && <>
        <Field label={t('Identidade')} hint={how === 'given' ? undefined : firefox ? t('No Firefox, só os núcleos mudam.') : how === 'random' ? t('Cada perfil recebe núcleos, memória, assinatura de imagem e áudio e placa de vídeo sorteados. A placa é da mesma marca da deste computador, se for NVIDIA, AMD ou Intel. De outra marca, fica a real.') : t('Cada perfil recebe núcleos, memória e assinatura de imagem e áudio sorteados. A placa de vídeo é a deste computador.')}>
          <select value={how} onChange={(e) => choose(e.target.value as NewIdentity)}><option value="auto">{t('Automática')}</option><option value="random">{t('Toda aleatória')}</option><option value="given">{t('Definir agora')}</option></select>
        </Field>
        {how === 'given' && <IdentityFields fp={fp} setFp={setFp} engine={engine} many={many} note={many ? sentences(t('Todos os perfis ficam com estes valores.'), ownSignature(fp, firefox) && t('Só a assinatura de imagem e áudio é própria de cada um.')) : undefined} />}
      </>}
      <button type="submit" hidden />
      </form>
      {leaving}
    </Dialog>
  );
}

function Recolor({ first = '', many, onSave, onClose }: { first?: string; many: boolean; onSave: (color: string) => void; onClose: () => void }) {
  const [color, setColor] = useState(first);
  return (
    <Dialog title={t('Cor dos perfis selecionados')} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" onClick={() => { onSave(color); onClose(); }}>{t('Aplicar')}</Button></>}>
      <ColorField auto={many ? t('Automática: uma diferente para cada um') : t('Automática: diferente das outras')} value={color} onChange={setColor} />
    </Dialog>
  );
}

interface Preview {
  count: number; used: string[]; ignored: string[]; newGroups: string[]; newStatuses: string[]; problems: string[];
  sample: { name: string; group: string; status: string; tags: string[]; proxy: string | null; cookies: number; username: string; hasPassword: boolean }[];
}

function ImportProfiles({ onClose }: { onClose: () => void }) {
  const { attempt, notify } = useApp();
  const [file, setFile] = useState('');
  const [seen, setSeen] = useState<Preview | null>(null);
  const [busy, setBusy] = useState(false);
  const template = { fingerprint: { canvasNoise: true, audioNoise: true } };
  const choose = () => attempt(async () => {
    const path = await pickFile({ filters: [{ name: t('Planilha ou texto'), extensions: ['xlsx', 'xls', 'ods', 'csv', 'tsv', 'txt'] }] });
    if (typeof path !== 'string') return;
    setSeen(null);
    setFile(path);
    setSeen(await call<Preview>('preview_import', { path, template }));
  });
  const model = () => attempt(async () => {
    const path = await save({ defaultPath: `${t('modelo-perfis')}.xlsx`, filters: [{ name: t('Planilha'), extensions: ['xlsx'] }] });
    if (path) { await call('save_import_model', { path }); notify(true, t('Planilha de exemplo salva')); }
  });
  const create = async () => {
    setBusy(true);
    const ok = await attempt(async () => { const n = await call<number>('import_profiles', { path: file, template }); notify(true, plural(n, 'perfil criado', 'perfis criados')); });
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog size="wide" title={t('Criar perfis por planilha')} onClose={() => !busy && onClose()} footer={<><Button kind="ghost" onClick={model}>{t('Salvar planilha de exemplo')}</Button><span className="grow" /><Button disabled={busy} onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!seen || seen.problems.length > 0 || busy} onClick={create}>{busy ? t('Criando') : seen ? plural(seen.count, 'Criar {n} perfil', 'Criar {n} perfis') : t('Criar perfis')}</Button></>}>
      <p className="note">{rich('Uma linha por perfil, com os títulos na primeira linha: nome, grupo, status, etiquetas, proxy, cookies, site, páginas, motor, usuário, senha, 2fa e notas. Nenhuma coluna é obrigatória. Em .txt, use blocos de <code>chave=valor</code> separados por uma linha em branco.')}</p>
      <div className="row"><Button icon={<FileSpreadsheet size={16} />} disabled={busy} onClick={choose}>{file ? t('Escolher outro arquivo') : t('Escolher arquivo')}</Button><span className="dim clip">{file.split(/[\\/]/).pop()}</span></div>
      {seen && <>
        {seen.problems.length > 0 && <div className="alert"><b>{t('Corrija antes de criar:')}</b><ul className="bullets">{seen.problems.slice(0, 8).map((x) => <li key={x}>{x}</li>)}</ul>{seen.problems.length > 8 && t('e mais {n}', { n: seen.problems.length - 8 })}</div>}
        {seen.ignored.length > 0 && <p className="note">{rich('Colunas que não serão usadas: <b>{list}</b>', { list: list(seen.ignored) })}</p>}
        {seen.newGroups.length > 0 && <p className="note">{rich('Grupos novos: <b>{list}</b>', { list: list(seen.newGroups) })}</p>}
        {seen.newStatuses.length > 0 && <p className="note">{rich('Status novos: <b>{list}</b>', { list: list(seen.newStatuses) })}</p>}
        {seen.sample.length > 0 && <div className="table-wrap"><table>
          <thead><tr><th>{t('Nome')}</th><th>{t('Grupo')}</th><th>{t('Proxy')}</th><th>{t('Conta')}</th><th>{t('Cookies')}</th></tr></thead>
          <tbody>{seen.sample.map((r, i) => <tr key={i}><td>{r.name || <span className="dim">{t('Perfil')}</span>}</td><td>{r.group}</td><td>{r.proxy}</td><td>{r.username}{r.hasPassword && <span className="dim"> · {t('com senha')}</span>}</td><td>{r.cookies || ''}</td></tr>)}</tbody>
        </table></div>}
        {seen.count > seen.sample.length && seen.sample.length > 0 && <p className="note">{plural(seen.count, 'As primeiras {shown} de {n} linha.', 'As primeiras {shown} de {n} linhas.', { shown: seen.sample.length })}</p>}
      </>}
    </Dialog>
  );
}

/** Grupos e status: nomes que a pessoa cria, renomeia e apaga. */
function Labels({ kind, onClose }: { kind: 'group' | 'status'; onClose: () => void }) {
  const { data, attempt } = useApp();
  const [name, setName] = useState('');
  const [removing, setRemoving] = useState<Group | Status | null>(null);
  const isGroup = kind === 'group';
  const all: (Group | Status)[] = isGroup ? data.groups : data.statuses;
  const newName = isGroup ? t('Nome do novo grupo') : t('Nome do novo status');
  const inside = (id: string) => data.profiles.filter((p) => (isGroup ? p.groupId : p.statusId) === id);
  const remove = (g: Group | Status) => attempt(() => call(`delete_${kind}`, { id: g.id }), isGroup ? t('Grupo apagado; os perfis continuam') : t('Status apagado; os perfis continuam'));
  const theirs = removing ? inside(removing.id) : [];
  const binned = theirs.filter((p) => p.deletedAt).length;
  const store = (x: Partial<Group>) => attempt(() => call(`save_${kind}`, { [kind]: x }));
  const add = async () => { if (name.trim() && await store({ name: name.trim(), position: all.length + 1, color: '#4a74d1' })) setName(''); };
  return (
    <Dialog title={isGroup ? t('Grupos') : t('Status##vários')} onClose={onClose} footer={<Button kind="primary" onClick={onClose}>{t('Pronto')}</Button>}>
      <form className="row" onSubmit={(e) => { e.preventDefault(); add(); }}><input autoFocus aria-label={newName} placeholder={newName} value={name} onChange={(e) => setName(e.target.value)} /><button className="btn" type="submit">{t('Adicionar')}</button></form>
      <ul className="list">
        {all.map((g) => (
          <li key={g.id}>
            {!isGroup && <input type="color" aria-label={t('Cor de {name}', { name: g.name })} defaultValue={g.color} onBlur={(e) => { if (e.target.value !== g.color) store({ ...g, color: e.target.value }); }} />}
            <input aria-label={isGroup ? t('Nome do grupo') : t('Nome do status')} defaultValue={g.name} onBlur={async (e) => { const el = e.currentTarget, n = el.value.trim(); if (n !== g.name && (!n || !(await store({ ...g, name: n })))) el.value = g.name; }} />
            <span className="dim nowrap">{plural(inside(g.id).filter((p) => !p.deletedAt).length, 'perfil', 'perfis')}</span>
            <IconButton label={isGroup ? t('Apagar grupo {name}', { name: g.name }) : t('Apagar status {name}', { name: g.name })} onClick={() => (inside(g.id).length ? setRemoving(g) : remove(g))}><Trash2 size={16} /></IconButton>
          </li>
        ))}
      </ul>
      {removing && <Confirm title={isGroup ? t('Apagar o grupo {name}?', { name: removing.name }) : t('Apagar o status {name}?', { name: removing.name })} action={isGroup ? t('Apagar grupo') : t('Apagar status')} onClose={() => setRemoving(null)} onConfirm={() => remove(removing)}>
        <p>{!binned ? (isGroup ? plural(theirs.length, '{n} perfil fica sem grupo.', '{n} perfis ficam sem grupo.') : plural(theirs.length, '{n} perfil fica sem status.', '{n} perfis ficam sem status.'))
          : theirs.length > 1 ? (isGroup ? plural(theirs.length, '{n} perfil fica sem grupo, {binned} deles na lixeira.', '{n} perfis ficam sem grupo, {binned} deles na lixeira.', { binned }) : plural(theirs.length, '{n} perfil fica sem status, {binned} deles na lixeira.', '{n} perfis ficam sem status, {binned} deles na lixeira.', { binned }))
            : isGroup ? t('1 perfil fica sem grupo (está na lixeira).') : t('1 perfil fica sem status (está na lixeira).')}{gap()}{isGroup ? t('Os dados continuam guardados, mas o app não anota quais eram: para voltar atrás, é preciso criar o grupo e escolhê-lo de novo em cada um.') : t('Os dados continuam guardados, mas o app não anota quais eram: para voltar atrás, é preciso criar o status e escolhê-lo de novo em cada um.')}</p>
      </Confirm>}
    </Dialog>
  );
}

export const splitTags = (text: string) => [...new Set(split(text))];

function Tags({ ids, known, onClose }: { ids: string[]; known: string[]; onClose: () => void }) {
  const { data, attempt } = useApp();
  const [text, setText] = useState('');
  const chosen = splitTags(text);
  const apply = async (add: boolean) => {
    const work = async () => {
      for (const id of ids) {
        const has = data.profiles.find((p) => p.id === id)?.tags ?? [];
        const next = add ? [...new Set([...has, ...chosen])] : has.filter((t) => !chosen.includes(t));
        if (next.length !== has.length) await call('patch_profiles', { ids: [id], patch: { tags: next } });
      }
    };
    if (await attempt(work, add ? t('Etiquetas acrescentadas') : t('Etiquetas retiradas'))) onClose();
  };
  return (
    <Dialog title={plural(ids.length, 'Etiquetas de {n} perfil', 'Etiquetas de {n} perfis')} onClose={onClose} footer={<><Button disabled={!chosen.length} onClick={() => apply(false)}>{t('Retirar')}</Button><Button kind="primary" disabled={!chosen.length} onClick={() => apply(true)}>{t('Acrescentar')}</Button></>}>
      <Field label={t('Etiquetas')} hint={t('Separe por vírgula.')}><input autoFocus value={text} placeholder={t('br, principal')} onChange={(e) => setText(e.target.value)} /></Field>
      {known.length > 0 && <div className="chips">{known.map((t) => <button key={t} type="button" className="chip" aria-pressed={chosen.includes(t)} onClick={() => setText((chosen.includes(t) ? chosen.filter((x) => x !== t) : [...chosen, t]).join(', '))}>{t}</button>)}</div>}
    </Dialog>
  );
}

function Distribute({ ids, onClose }: { ids: string[]; onClose: () => void }) {
  const { data, attempt } = useApp();
  const used = new Set(data.profiles.filter((p) => !ids.includes(p.id)).map((p) => p.proxyId));
  const [picked, setPicked] = useState<string[]>([]);
  const toggle = (id: string) => setPicked((p) => (p.includes(id) ? p.filter((x) => x !== id) : [...p, id]));
  const apply = async () => { if (await attempt(() => call('assign_proxies', { ids, proxyIds: picked }), t('Proxies distribuídos'))) onClose(); };
  const clear = async () => { if (await attempt(() => call('patch_profiles', { ids, patch: { proxyId: null } }), t('Proxies removidos dos perfis'))) onClose(); };
  const [clearing, setClearing] = useState(false);
  const using = data.profiles.filter((p) => ids.includes(p.id) && p.proxyId).length;
  return (
    <Dialog title={plural(ids.length, 'Proxies para {n} perfil', 'Proxies para {n} perfis')} onClose={onClose} footer={<><Button kind="ghost" onClick={() => (using ? setClearing(true) : clear())}>{t('Deixar sem proxy')}</Button><span className="grow" /><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!picked.length} onClick={apply}>{t('Distribuir')}</Button></>}>
      {data.proxies.length === 0 ? <p>{t('Nenhum proxy cadastrado. Adicione na página Proxies.')}</p> : <>
        <p className="note">{t('Os proxies são entregues na ordem da lista de perfis.')}{gap()}{picked.length > 0 && picked.length < ids.length && <b>{t('Há menos proxies do que perfis: alguns vão dividir o mesmo IP.')}</b>}</p>
        <Button kind="ghost" onClick={() => setPicked(data.proxies.filter((p) => !used.has(p.id)).map((p) => p.id))}>{t('Marcar os que ninguém usa')}</Button>
        <ul className="list">
          {data.proxies.map((p) => <li key={p.id}><label><input type="checkbox" checked={picked.includes(p.id)} onChange={() => toggle(p.id)} /> {p.name}</label><span className="dim">{used.has(p.id) ? t('{proxy} · em uso', { proxy: proxyLabel(p) }) : proxyLabel(p)}</span></li>)}
        </ul>
      </>}
      {clearing && <Confirm title={plural(using, 'Tirar o proxy de {n} perfil?', 'Tirar o proxy de {n} perfis?')} action={t('Deixar sem proxy')} onClose={() => setClearing(false)} onConfirm={clear}>
        <p>{using === 1 ? t('Na próxima abertura, ele sai pela sua conexão normal, e os sites veem o seu IP real. O app não guarda qual proxy era de cada um.') : t('Na próxima abertura, eles saem pela sua conexão normal, e os sites veem o seu IP real. O app não guarda qual proxy era de cada um.')}</p>
      </Confirm>}
    </Dialog>
  );
}
