import { Layers2, Pencil, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { gap, list, locale, plural, t } from './lang';
import { call, useApp } from './store';
import type { Kit } from './types';
import { Button, Confirm, Dialog, Field, IconButton } from './ui';

/** Os conjuntos salvos. Um clique abre todos os perfis, cada janela no seu lugar. */
export function KitBar() {
  const { data, sessions, open } = useApp();
  const [editing, setEditing] = useState<Kit | null>(null);
  if (!data.kits.length) return null;
  const live = new Set(sessions.running.map((r) => r.profileId));
  return (
    <div className="kits" role="group" aria-label={t('Conjuntos')}>
      {[...data.kits].sort((a, b) => a.name.localeCompare(b.name, locale(), { numeric: true })).map((k) => {
        const here = data.profiles.filter((p) => !p.deletedAt && k.seats.some((s) => s.profileId === p.id));
        const on = here.filter((p) => live.has(p.id)).length, coming = here.some((p) => sessions.opening.includes(p.id));
        return (
          <span key={k.id} className="kit">
            <button type="button" disabled={!here.length} title={t('Abre {names}', { names: list(here.map((p) => p.name)) })} aria-label={t('Abrir o conjunto {name}', { name: k.name })} onClick={() => open([], { kit: k.id })}>
              <Layers2 size={15} aria-hidden /><b className="clip">{k.name}</b><small>{coming ? t('abrindo…') : on ? t('{on} de {total} abertos', { on, total: here.length }) : plural(here.length, 'perfil', 'perfis')}</small>
            </button>
            <IconButton label={t('Mudar o conjunto {name}', { name: k.name })} onClick={() => setEditing(k)}><Pencil size={14} /></IconButton>
          </span>
        );
      })}
      {editing && <KitDialog kit={editing} ids={editing.seats.map((s) => s.profileId)} onClose={() => setEditing(null)} />}
    </div>
  );
}

/** Cria um conjunto com os perfis indicados ou muda um que já existe. */
export function KitDialog({ kit, ids, onClose }: { kit?: Kit; ids: string[]; onClose: () => void }) {
  const { data, sessions, attempt } = useApp();
  const [name, setName] = useState(kit?.name ?? '');
  const [picked, setPicked] = useState(ids);
  const [leaving, setLeaving] = useState(false);
  const windows = new Set(sessions.running.filter((r) => !r.headless).map((r) => r.profileId));
  const profiles = data.profiles.filter((p) => !p.deletedAt);
  const chosen = profiles.filter((p) => picked.includes(p.id)).map((p) => p.id), seen = chosen.filter((id) => windows.has(id)).length;
  const toggle = (id: string) => setPicked((l) => (l.includes(id) ? l.filter((x) => x !== id) : [...l, id]));
  const save = async () => { if (await attempt(() => call('save_kit', { id: kit?.id ?? null, name, profiles: chosen }), kit ? t('Conjunto atualizado') : t('Conjunto {name} salvo', { name: name.trim() }))) onClose(); };
  return (
    <Dialog title={kit ? t('Conjunto {name}', { name: kit.name }) : t('Salvar conjunto')} onClose={onClose} footer={<>{kit && <Button kind="ghost" icon={<Trash2 size={15} />} onClick={() => setLeaving(true)}>{t('Apagar')}</Button>}<span className="grow" /><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!name.trim() || !chosen.length} onClick={save}>{t('Salvar')}</Button></>}>
      <Field label={t('Nome')}><input autoFocus value={name} placeholder={t('Loja, Jogos da noite…')} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter' && name.trim() && chosen.length) save(); }} /></Field>
      <fieldset className="field"><legend>{t('Perfis')}</legend>
        <div className="kit-list">{profiles.map((p) => <label key={p.id} className="check"><input type="checkbox" checked={picked.includes(p.id)} onChange={() => toggle(p.id)} /><i className="hex on" style={{ '--c': p.color } as React.CSSProperties} /><span className="clip grow">{p.name}</span>{windows.has(p.id) && <small className="dim">{t('aberto')}</small>}</label>)}</div>
      </fieldset>
      <p className="note">{seen === 0 ? t('Nenhum destes está aberto agora.') : seen === 1 ? t('O lugar e o tamanho de uma janela aberta ficam guardados como estão agora.') : plural(seen, 'O lugar e o tamanho de {n} janela aberta ficam guardados como estão agora.', 'O lugar e o tamanho de {n} janelas abertas ficam guardados como estão agora.')}{seen < chosen.length && `${gap()}${kit ? t('Quem está fechado mantém o lugar que já tinha.') : t('Quem está fechado abre onde o navegador escolher: para guardar o lugar, abra e salve de novo.')}`}</p>
      {leaving && <Confirm title={t('Apagar o conjunto {name}?', { name: kit!.name })} action={t('Apagar')} onClose={() => setLeaving(false)} onConfirm={async () => { if (await attempt(() => call('delete_kit', { id: kit!.id }), t('Conjunto apagado'))) onClose(); }}><p>{t('Os perfis continuam na lista, com os dados deles.')}</p></Confirm>}
    </Dialog>
  );
}
