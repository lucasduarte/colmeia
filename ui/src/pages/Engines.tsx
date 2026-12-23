import { open } from '@tauri-apps/plugin-dialog';
import { Download, FolderOpen, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { gap, list as names, plural, t } from '../lang';
import { going } from '../pending';
import { call, useApp } from '../store';
import type { Engine } from '../types';
import { Button, bytes, Confirm, Empty, IconButton } from '../ui';

const ORIGIN = { system: t('instalado no Windows'), downloaded: t('baixado pelo app'), custom: t('adicionado por você') };

export function Engines() {
  const { data, downloads, attempt, change } = useApp();
  const [versions, setVersions] = useState<[string, string][] | null>(null);
  const [version, setVersion] = useState('');
  const [busy, setBusy] = useState('');
  const missing = (e: Engine) => data.missingEngines.includes(e.id);
  const users = (e: Engine) => data.profiles.filter((p) => p.engineId === e.id && !p.deletedAt).length;
  // `busy` só cobre o instante até a primeira porcentagem: sair da página o apaga, e o download continua. O mesmo motor
  // também pode estar vindo sozinho, depois de restaurar um backup, e aí a chave é o id dele.
  const job = (idle: string, ...keys: string[]) => {
    const percent = going(downloads, keys), mine = !!busy && keys.includes(busy);
    return { on: percent !== null || mine, text: percent === null ? (mine ? t('Baixando') : idle) : percent < 100 ? t('Baixando {percent}%', { percent }) : t('Instalando') };
  };
  const fetchAgain = async (e: Engine) => { setBusy(e.id); await attempt(() => call('fetch_engine', { id: e.id }), t('{name} pronto para usar', { name: e.name })); setBusy(''); };
  const downloadLight = async () => { setBusy('leve'); await attempt(() => call('download_light'), t('Motor leve pronto; escolha ao rodar um roteiro ou em Perfis, Mais ações')); setBusy(''); };
  const [firefox, setFirefox] = useState<{ version: string; size: number } | null>(null);
  useEffect(() => { call<{ version: string; size: number }>('firefox_offer').then(setFirefox); }, []);
  const [removing, setRemoving] = useState<Engine | null>(null);
  const list = () => attempt(async () => { const v = await call<[string, string][]>('downloadable_engines'); setVersions(v); setVersion(v[0]?.[0] ?? ''); });
  const download = async () => {
    const url = versions!.find(([v]) => v === version)![1];
    setBusy(version);
    await attempt(() => call('download_engine', { version, url }), t('{name} pronto para usar', { name: `Chrome for Testing ${version}` }));
    setBusy('');
  };
  const downloadFirefox = async () => {
    setBusy(firefox!.version);
    await attempt(() => call('download_firefox'), t('Firefox pronto para usar; escolha em cada perfil, na aba Geral'));
    setBusy('');
  };
  const add = async () => {
    const path = await open({ filters: [{ name: t('Navegador'), extensions: ['exe'] }] });
    if (typeof path === 'string') attempt(() => call('add_engine', { name: '', path }), t('Motor adicionado'));
  };
  // O mesmo motor, em outro lugar: os perfis que o usam continuam com ele.
  const point = async (e: Engine) => {
    const path = await open({ filters: [{ name: t('Navegador'), extensions: ['exe'] }] });
    if (typeof path === 'string') attempt(() => call('point_engine', { id: e.id, path }), t('{name} pronto para usar', { name: e.name }));
  };
  const light = job(data.light && !missing(data.light) ? t('Buscar versão mais nova') : t('Baixar motor leve'), 'leve', ...Object.keys(downloads).filter((k) => k.startsWith('leve-')));
  const fox = firefox && job(t('Baixar Firefox'), firefox.version, `camoucat-${firefox.version}`);
  const chrome = job(t('Baixar'), version, `cft-${version}`);
  // Ao voltar à página, a lista de versões ainda não foi pedida.
  const coming = Object.keys(downloads).find((k) => /^(cft-)?[\d.]+$/.test(k))?.replace('cft-', '');
  const orphans = removing ? users(removing) : 0;
  return (
    <>
      <header className="page-head"><h1>{t('Motores')}</h1><span className="grow" /><Button icon={<FolderOpen size={16} />} onClick={add}>{t('Adicionar executável…')}</Button></header>
      {data.engines.length === 0 ? <Empty title={t('Nenhum navegador encontrado')}><p>{t('Baixe um abaixo ou aponte um executável baseado em Chromium.')}</p></Empty> : (
        <ul className="list big">{data.engines.map((e) => {
          const isDefault = data.settings.defaultEngineId === e.id;
          const uses = users(e);
          const again = job(t('Baixar de novo'), e.id);
          return (
            <li key={e.id}>
              <span className="grow clip"><b>{e.name}</b> <span className="dim">{e.version}</span><small>{names([...(e.kind === 'firefox' ? ['Camoucat'] : []), ORIGIN[e.origin]])}{uses > 0 && ` · ${plural(uses, 'escolhido em {n} perfil', 'escolhido em {n} perfis')}`}</small></span>
              {missing(e) && (e.origin === 'downloaded' ? <Button icon={<Download size={16} />} disabled={!!busy || again.on} onClick={() => fetchAgain(e)}>{again.text}</Button> : <><span className="warn">{t('arquivo não encontrado')}</span><Button icon={<FolderOpen size={16} />} onClick={() => point(e)}>{t('Apontar arquivo…')}</Button></>)}
              {isDefault ? <span className="tag">{t('padrão')}</span> : <Button kind="ghost" onClick={() => change({ defaultEngineId: e.id }, t('{name} é o motor padrão', { name: e.name }))}>{t('Tornar padrão')}</Button>}
              {e.origin !== 'system' && <IconButton label={t('Remover {name}', { name: e.name })} onClick={() => setRemoving(e)}><Trash2 size={16} /></IconButton>}
            </li>
          );
        })}</ul>
      )}
      <div className="card">
        <h2>{t('Motor leve')}</h2>
        <p className="note">{t('O Chrome sem janela do Google, para roteiros, agendamentos e perfis abertos em segundo plano. Gasta de 20% a 35% menos memória que os outros. Não mostra nada na tela, não carrega extensões e, embora não se declare automatizado, um site atento o distingue de um Chrome comum, por não ter plugins nem placa de vídeo. Onde isso importa, use Abrir sem janela, no motor do perfil. Os logins do perfil vão e voltam; o resto dos dados fica separado.')}</p>
        <div className="row">
          {data.light && !missing(data.light) && <span>{data.light.version ? t('Versão {version}', { version: data.light.version }) : t('Pronto para usar')}</span>}
          <Button icon={<Download size={16} />} disabled={!!busy || light.on} onClick={downloadLight}>{light.text}</Button>
          {data.light ? <IconButton label={t('Remover motor leve')} onClick={() => setRemoving(data.light)}><Trash2 size={16} /></IconButton> : <span className="dim">{t('{size}; instalado ocupa {installed}', { size: bytes(124e6), installed: bytes(290e6) })}</span>}
        </div>
      </div>
      {firefox && fox && !data.engines.some((e) => e.kind === 'firefox' && e.version === firefox.version) && <div className="card">
        <h2>Firefox</h2>
        <p className="note">{t('O app usa o Camoucat, um projeto aberto que adapta o Firefox para perfis separados: fuso, idioma e localização valem dentro do próprio navegador. O Firefox da Mozilla não serve porque se declara automatizado aos sites. A interface dele é em inglês e a versão só muda quando o app mudar.')}</p>
        <div className="row"><Button icon={<Download size={16} />} disabled={!!busy || fox.on} onClick={downloadFirefox}>{fox.text}</Button><span className="dim">{t('{size}; instalado ocupa {installed}', { size: bytes(firefox.size), installed: bytes(400e6) })}</span></div>
      </div>}
      <div className="card">
        <h2>{t('Chrome em outra versão')}</h2>
        <p className="note">{t('Chrome for Testing, distribuído pelo Google. Não se atualiza sozinho: a versão fica fixa, o que é bom para testes e ruim para segurança se ficar muito antiga.')}</p>
        {!versions ? <Button onClick={list}>{t('Ver versões disponíveis')}</Button> : (
          <div className="row">
            <select aria-label={t('Versão')} value={version} disabled={!!busy} onChange={(e) => setVersion(e.target.value)}>{versions.map(([v]) => <option key={v}>{v}</option>)}</select>
            <Button kind="primary" icon={<Download size={16} />} disabled={!!busy || chrome.on || data.engines.some((e) => e.id === `cft-${version}`)} onClick={download}>{chrome.text}</Button>
          </div>
        )}
        {coming && (!versions || coming !== version) && <p className="note" role="status">{t('Versão {version}: {progress}', { version: coming, progress: job('', coming, `cft-${coming}`).text })}</p>}
      </div>
      {removing && <Confirm title={t('Remover {name}?', { name: removing.name })} action={t('Remover motor')} onClose={() => setRemoving(null)} onConfirm={() => attempt(() => call('delete_engine', { id: removing.id }), t('Motor removido'))}>{orphans > 0 && <p className="alert">{plural(orphans, '{n} perfil usa este motor e não vai abrir até você escolher outro nele.', '{n} perfis usam este motor e não vão abrir até você escolher outro neles.')}</p>}<p>{t('Os dados dos perfis continuam guardados.')}{gap()}{removing.origin === 'downloaded' ? t('Os arquivos baixados serão apagados.') : t('O navegador continua instalado no computador.')}</p></Confirm>}
    </>
  );
}
