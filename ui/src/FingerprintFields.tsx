// Os campos do lugar e da identidade, iguais ao criar um perfil e ao editar um que já existe.
import { Dices } from 'lucide-react';
import { useState } from 'react';
import { gap, split, t } from './lang';
import { num, readDegrees, shown } from './number';
import { call, useApp } from './store';
import type { Engine, Fingerprint, Source } from './types';
import { Button, Field, Toggle } from './ui';
import { zoneLost, zoneName, ZONES } from './zone';

/** `setFp` parte do que está na tela na hora: o sorteio chega depois de esperar o núcleo. */
interface Fields { fp: Fingerprint; setFp: (x: Partial<Fingerprint>) => void }

/** Uma identidade sorteada, sem mexer no lugar nem no user agent. */
export async function draw(fingerprint: Fingerprint): Promise<Partial<Fingerprint>> {
  const { seed, cpuCores, memoryGb, webglVendor, webglRenderer, canvasNoise, audioNoise } = await call<Fingerprint>('renewed_fingerprint', { fingerprint });
  return { seed, cpuCores, memoryGb, webglVendor, webglRenderer, canvasNoise, audioNoise };
}

/** Vai depois do campo do proxy: cada opção fica ao lado do seu valor numa grade de duas colunas. */
export function LocationFields({ fp, setFp }: Fields) {
  const lostZone = zoneLost(fp);
  const source = (label: string, key: 'timezoneSource' | 'languageSource' | 'geoSource') => (
    <Field label={label}>
      <select value={fp[key]} onChange={(e) => setFp({ [key]: e.target.value as Source })}>
        <option value="proxy">{t('Acompanhar o proxy')}</option><option value="system">{t('Usar o deste computador')}</option><option value="custom">{t('Definir manualmente')}</option>
      </select>
    </Field>
  );
  return (
    <>
      <Field label="WebRTC"><select value={fp.webrtc} onChange={(e) => setFp({ webrtc: e.target.value as Fingerprint['webrtc'] })}><option value="proxy">{t('Só pelo proxy (esconde o IP real)')}</option><option value="real">{t('Normal')}</option><option value="disabled">{t('Desativado')}</option></select></Field>
      {source(t('Fuso horário'), 'timezoneSource')}
      {fp.timezoneSource === 'custom' ? <Field label={t('Fuso')} hint={lostZone ? <span className="warn">{t('Este fuso não existe. Escolha um da lista.')}</span> : undefined}><input list="fusos" value={fp.timezone ?? ''} placeholder={t('America/Sao_Paulo')} onChange={(e) => setFp({ timezone: e.target.value })} onBlur={() => setFp({ timezone: zoneName(fp.timezone ?? '') })} /><datalist id="fusos">{ZONES.map((z) => <option key={z} value={z} />)}</datalist></Field> : <span />}
      {source(t('Idioma'), 'languageSource')}
      {fp.languageSource === 'custom' ? <Languages value={fp.languages} onChange={(languages) => setFp({ languages })} /> : <span />}
      {source(t('Localização'), 'geoSource')}
      {fp.geoSource === 'custom' ? <div className="cols"><Degrees label={t('Latitude')} max={90} value={fp.latitude} onChange={(latitude) => setFp({ latitude })} /><Degrees label={t('Longitude')} max={180} value={fp.longitude} onChange={(longitude) => setFp({ longitude })} /></div> : <span />}
    </>
  );
}

/** `note` continua a explicação do sorteio. Em vários perfis de uma vez, cada um tem a sua assinatura, e nenhuma aparece. */
export function IdentityFields({ fp, setFp, engine, note, many }: Fields & { engine?: Engine; note?: string; many?: boolean }) {
  const { attempt } = useApp();
  const firefox = engine?.kind === 'firefox', major = engine?.version.split('.')[0];
  // O Firefox ignora o de outro navegador.
  const wrongUa = !!fp.userAgent && !!engine && fp.userAgent.includes('Firefox/') !== firefox;
  const uaMajor = fp.userAgent?.match(/(?:Chrome|Firefox)\/(\d+)/)?.[1];
  const renew = () => attempt(async () => { const drawn = await draw(fp); setFp(drawn); });

  return (
    <>
      <div className="row">
        <Button icon={<Dices size={16} />} onClick={renew}>{t('Gerar identidade aleatória')}</Button>
        {!firefox && !many && <span className="dim" title={t('Muda junto com a identidade e decide a variação de imagem e áudio')}>{t('Assinatura {code}', { code: fp.seed.toString(16).padStart(8, '0') })}</span>}
      </div>
      <p className="note">{firefox ? t('No Firefox, só os núcleos mudam.') : t('Troca os núcleos, a memória, a placa de vídeo e a assinatura de imagem e áudio.')}{note && gap()}{note}</p>
      <div className="cols">
        <Field label={t('Núcleos de CPU')}><select value={fp.cpuCores ?? ''} onChange={(e) => setFp({ cpuCores: num(e.target.value) })}><option value="">{t('Real')}</option>{[2, 4, 6, 8, 10, 12, 16, 20, 24, 32].map((n) => <option key={n}>{n}</option>)}</select></Field>
        {!firefox && <><Field label={t('Memória (GB)')}><select value={fp.memoryGb ?? ''} onChange={(e) => setFp({ memoryGb: num(e.target.value) })}><option value="">{t('Real')}</option>{[2, 4, 8, 16, 32].map((n) => <option key={n}>{n}</option>)}</select></Field>
        <Toggle label={t('Variar imagem (canvas)')} hint={t('Diferencia a assinatura gráfica entre perfis.')} checked={fp.canvasNoise} onChange={(v) => setFp({ canvasNoise: v })} />
        <Toggle label={t('Variar áudio')} hint={t('Diferencia a assinatura de áudio entre perfis.')} checked={fp.audioNoise} onChange={(v) => setFp({ audioNoise: v })} />
        <Field label={t('Fabricante da placa de vídeo')} hint={t('Vazio usa o real.')}><input value={fp.webglVendor ?? ''} placeholder="Google Inc. (NVIDIA)" onChange={(e) => setFp({ webglVendor: e.target.value || null })} /></Field>
        <Field label={t('Placa de vídeo')} hint={t('Vazio usa a real.')}><input value={fp.webglRenderer ?? ''} onChange={(e) => setFp({ webglRenderer: e.target.value || null })} /></Field></>}
      </div>
      {firefox && <p className="note">{t('No Firefox, memória, placa de vídeo, imagem e áudio não se ajustam: ele não informa a memória e já mostra uma placa genérica, igual à de muita gente.')}</p>}
      <Field label={t('User agent')} hint={wrongUa ? <span className="warn">{firefox ? t('Este é de outro navegador e será ignorado pelo Firefox.') : t('Este é do Firefox, e o motor não é. Sites percebem essa diferença.')}</span> : uaMajor && major && uaMajor !== major ? <span className="warn">{t('O motor é a versão {engine} e o user agent diz {agent}. Sites percebem essa diferença.', { engine: major, agent: uaMajor })}</span> : t('Vazio usa o do próprio motor, que é o mais coerente.')}><input value={fp.userAgent ?? ''} onChange={(e) => setFp({ userAgent: e.target.value || null })} /></Field>
    </>
  );
}

function Languages({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const [text, setText] = useState(value.join(', '));
  return <Field label={t('Idiomas, em ordem')}><input value={text} placeholder={t('pt-BR, pt, en')} onChange={(e) => { setText(e.target.value); onChange(e.target.value.split(/\s+/).flatMap(split)); }} /></Field>;
}

function Degrees({ label, max, value, onChange }: { label: string; max: number; value: number | null; onChange: (v: number | null) => void }) {
  const [text, setText] = useState(value === null ? '' : shown(value));
  return (
    <Field label={label} hint={text.trim() && readDegrees(text, max) === null ? <span className="warn">{t('Um número de -{max} a {max}.', { max })}</span> : undefined}>
      <input inputMode="decimal" value={text} onChange={(e) => { setText(e.target.value); onChange(readDegrees(e.target.value, max)); }} />
    </Field>
  );
}
