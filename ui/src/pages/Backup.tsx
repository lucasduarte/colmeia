import { open, save } from '@tauri-apps/plugin-dialog';
import { Archive, FolderOpen } from 'lucide-react';
import { useEffect, useState } from 'react';
import { gap, list, plural, sentences, t } from '../lang';
import { rich } from '../rich';
import { call, useApp } from '../store';
import { ago, bytes, Button, Dialog, Field, Toggle } from '../ui';

interface Info { path: string; bytes: number; profiles: number; partial: string[]; leftOut: string[] }

/** Faz o backup e conta o que entrou. */
export async function saveBackup(dest: string | null, only: string[] | null) {
  const i = await call<Info>('backup', { dest, password: null, only });
  const extra = i.partial.length > 0 && t('Abertos ou com arquivos que não puderam ser lidos: {list}. Feche-os e faça outro para uma cópia completa.', { list: list(i.partial) });
  const out = i.leftOut.length > 0 && t('Ficaram de fora, por serem locais: {list}.', { list: list(i.leftOut) });
  return sentences(plural(i.profiles, 'Backup de {n} perfil salvo ({size}).', 'Backup de {n} perfis salvo ({size}).', { size: bytes(i.bytes) }), out, extra);
}

interface Restored { added: number; kept: number; trashed: number; partial: boolean; previous: string | null; schedules: number; schedulesOn: number; settings: boolean; refused: string[]; missingEngines: string[] }

export function Backup() {
  const { data, sessions, backup, attempt, change, notify } = useApp();
  const s = data.settings;
  const [password, setPassword] = useState(s.backupPassword);
  const [again, setAgain] = useState(s.backupPassword);
  // Restaurar um backup pode trazer outra senha.
  useEffect(() => { setPassword(s.backupPassword); setAgain(s.backupPassword); }, [s.backupPassword]);
  const [busy, setBusy] = useState(false);
  const [restoring, setRestoring] = useState<string | null>(null);
  const ready = s.backupPassword.length > 0;

  const run = async (choose: boolean) => {
    const dest = choose ? await save({ defaultPath: 'colmeia.colmeia', filters: [{ name: t('Backup da Colmeia'), extensions: ['colmeia'] }] }) : null;
    if (choose && !dest) return;
    setBusy(true);
    await attempt(async () => notify(true, await saveBackup(dest, null)));
    setBusy(false);
  };
  const pickFile = async () => { const f = await open({ filters: [{ name: t('Backup da Colmeia'), extensions: ['colmeia'] }] }); if (typeof f === 'string') setRestoring(f); };
  const pickDir = async () => { const d = await open({ directory: true }); if (typeof d === 'string') change({ backupDir: d }, t('Pasta de backup alterada')); };

  return (
    <>
      <header className="page-head"><h1>{t('Backup')}</h1></header>
      <div className="stack narrow">
        <div className="card">
          <h2>{t('Fazer backup agora')}</h2>
          <p className="note">{rich('Um arquivo cifrado com o app inteiro: perfis com logins, abas e dados dos sites, proxies, extensões, roteiros, resultados, consumo e configurações. Último: <b>{when}</b>.', { when: ago(s.lastBackupAt) })}{sessions.running.length > 0 && `${gap()}${t('Para uma cópia completa, feche os perfis abertos antes.')}`}</p>
          <div className="row"><Button kind="primary" icon={<Archive size={16} />} disabled={!ready || busy} onClick={() => run(false)}>{busy ? (backup ? t('Salvando {done} de {total}', { done: backup.done, total: backup.total }) : t('Salvando')) : t('Fazer backup')}</Button><Button disabled={!ready || busy} onClick={() => run(true)}>{t('Salvar em…')}</Button><Button onClick={pickFile} disabled={busy}>{t('Restaurar…')}</Button></div>
          <Toggle label={t('Incluir os arquivos baixados pelos perfis')} hint={t('Só os da pasta do app. O backup fica maior.')} checked={s.backupDownloads} onChange={(backupDownloads) => change({ backupDownloads })} />
          {!ready && <p className="alert">{t('Defina a senha abaixo para liberar o backup.')}</p>}
        </div>
        <form className="card" onSubmit={(e) => { e.preventDefault(); change({ backupPassword: password }, t('Senha de backup salva')); }}>
          <h2>{t('Senha')}</h2>
          <p className="note">{rich('Fica guardada neste Windows para você não digitar a cada backup. Em outro computador ela será pedida. <b>Sem a senha, ninguém abre o arquivo, nem você: anote em lugar seguro.</b> Trocar a senha não muda os backups antigos.')}</p>
          <div className="cols">
            <Field label={t('Senha')} hint={t('Pelo menos 8 caracteres.')}><input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} /></Field>
            <Field label={t('Repita a senha')} hint={again && again !== password ? <span className="warn">{t('As senhas não são iguais.')}</span> : undefined}><input type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} /></Field>
          </div>
          <div className="row"><button className="btn" type="submit" disabled={password.length < 8 || password !== again || password === s.backupPassword}>{t('Salvar senha')}</button></div>
        </form>
        <div className="card">
          <h2>{t('Automático')}</h2>
          <div className="cols">
            <Field label={t('Frequência')} hint={t('Roda enquanto o app estiver aberto.')}><select disabled={!ready && !s.backupEveryHours} value={s.backupEveryHours} onChange={(e) => change({ backupEveryHours: +e.target.value })}><option value={0}>{t('Desligado')}</option><option value={6}>{t('A cada 6 horas')}</option><option value={24}>{t('Todo dia')}</option><option value={168}>{t('Toda semana')}</option></select></Field>
            <Field label={t('Manter os últimos')}><select value={s.backupKeep} onChange={(e) => change({ backupKeep: +e.target.value })}>{[3, 7, 14, 30].map((n) => <option key={n} value={n}>{plural(n, 'backup', 'backups')}</option>)}</select></Field>
          </div>
          <Field label={t('Pasta')} hint={t('Escolha uma pasta do Google Drive, OneDrive ou Dropbox para ter cópia na nuvem.')}><div className="row"><input readOnly value={s.backupDir} /><Button onClick={pickDir}>{t('Mudar…')}</Button><Button icon={<FolderOpen size={16} />} onClick={() => attempt(() => call('open_folder', { which: 'backups' }))}>{t('Abrir')}</Button></div></Field>
        </div>
      </div>
      {restoring && <Restore file={restoring} saved={s.backupPassword} onClose={() => setRestoring(null)} />}
    </>
  );
}

function Restore({ file, saved, onClose }: { file: string; saved: string; onClose: () => void }) {
  const { data, sessions, attempt, notify } = useApp();
  const [blank] = useState(() => [data.profiles, data.proxies, data.scripts, data.extensions, data.groups].every((x) => x.length === 0));
  const [mode, setMode] = useState<'merge' | 'replace'>(blank ? 'replace' : 'merge');
  const [password, setPassword] = useState(saved);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    const ok = await attempt(async () => {
      const r = await call<Restored>('restore', { file, password, mode });
      notify(true, sentences(
        // São duas contagens, e cada uma pede o seu plural: `restored` já chega pronta.
        r.kept ? plural(r.kept, '{restored}, {n} já existia e não mudou.', '{restored}, {n} já existiam e não mudaram.', { restored: plural(r.added, 'perfil restaurado', 'perfis restaurados') }) : plural(r.added, '{n} perfil restaurado.', '{n} perfis restaurados.'),
        r.trashed > 0 && plural(r.trashed, '{n} deles está na lixeira daqui; restaure pela lixeira, em Perfis.', '{n} deles estão na lixeira daqui; restaure pela lixeira, em Perfis.'),
        mode === 'replace' && !r.settings && !r.partial && t('Este backup é de uma versão anterior da Colmeia, que não guardava as configurações: confira em API e ajustes.'),
        r.schedulesOn > 0 ? plural(r.schedulesOn, '{n} agendamento já está ligado.', '{n} agendamentos já estão ligados.') : r.schedules > 0 && t('Os agendamentos voltaram desligados; ligue em Automação os que quiser usar.'),
        r.missingEngines.length > 0 && t('Falta neste computador: {list}. O app está baixando de novo o que pode; acompanhe em Motores.', { list: list(r.missingEngines) }),
        r.refused.length > 0 && plural(r.refused.length, 'O antivírus deste computador não deixou voltar {n} arquivo: {list}.', 'O antivírus deste computador não deixou voltar {n} arquivos: {list}.', { list: `${list(r.refused.slice(0, 5))}${r.refused.length > 5 ? '…' : ''}` }),
        r.previous && t('O que havia antes ficou em {path}', { path: r.previous }),
      ), { stay: true });
    });
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog title={t('Restaurar backup')} onClose={() => !busy && onClose()} footer={<><Button disabled={busy} onClick={onClose}>{t('Cancelar')}</Button><Button kind={mode === 'replace' && !blank ? 'danger' : 'primary'} disabled={busy || !password || sessions.running.length > 0} onClick={run}>{busy ? t('Restaurando') : blank ? t('Restaurar tudo') : mode === 'replace' ? t('Substituir tudo') : t('Adicionar perfis')}</Button></>}>
      <p className="note clip">{file}</p>
      {blank ? <p>{t('Volta tudo como estava no dia do backup: perfis, logins, configurações e o resto. Os agendamentos ligados voltam ligados: se o outro computador continuar em uso, desligue-os num dos dois. Os navegadores que o app tinha baixado são baixados de novo.')}</p> : <div className="choices">
        <label><input type="radio" name="modo" checked={mode === 'merge'} onChange={() => setMode('merge')} /><span><b>{t('Adicionar o que falta')}</b><small>{t('Traz perfis que não existem aqui. Os atuais não mudam.')}</small></span></label>
        <label><input type="radio" name="modo" checked={mode === 'replace'} onChange={() => setMode('replace')} /><span><b>{t('Substituir tudo')}</b><small>{t('Volta tudo como estava no dia do backup, com as configurações e os agendamentos ligados. O estado atual é guardado em uma pasta separada. Não serve para um arquivo de só alguns perfis.')}</small></span></label>
      </div>}
      <Field label={t('Senha do backup')}><input type="password" autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} /></Field>
      {sessions.running.length > 0 && <p className="alert">{sessions.running.length === 1 ? t('Feche o navegador aberto para continuar.') : plural(sessions.running.length, 'Feche o {n} navegador aberto para continuar.', 'Feche os {n} navegadores abertos para continuar.')} <Button onClick={() => attempt(() => call('close_everything'))}>{t('Fechar todos')}</Button></p>}
    </Dialog>
  );
}
