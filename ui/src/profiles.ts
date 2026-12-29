// O que as telas decidem sobre os perfis. Sem React nem Tauri, para ui/test conferir as regras sem abrir a tela.
import { list, plain, plural, sentences, t } from './lang.ts';
import type { Fingerprint, NewIdentity, Profile, Reminder, Running } from './types';
import { zoneLost, zoneName } from './zone.ts';

export const NO_FILTER = { query: '', group: '', status: '', tag: '', favorite: false };

/** Os que a lista mostra: os da lixeira ou os outros, com o filtro. */
export function visible(profiles: Profile[], filter: typeof NO_FILTER, trash: boolean) {
  const q = plain(filter.query.trim());
  const same = (wanted: string, has: string | null) => !wanted || (wanted === '-' ? !has : has === wanted);
  return profiles.filter((p) => !!p.deletedAt === trash
    && same(filter.group, p.groupId) && same(filter.status, p.statusId)
    && (!filter.tag || p.tags.includes(filter.tag)) && (!filter.favorite || p.favorite)
    && (!q || plain(`${p.name} ${p.notes} ${p.tags.join(' ')} ${p.account.username}`).includes(q)));
}

/** Os que uma ação em massa alcança: os marcados que o filtro está mostrando. */
export const marked = (shown: Pick<Profile, 'id'>[], picked: Set<string>) => shown.filter((p) => picked.has(p.id)).map((p) => p.id);

/** Os primeiros nomes e quantos faltam, sem o ponto do fim. */
export const few = (items: readonly string[], most = 5) => (items.length > most ? t('{names} e mais {n}', { names: list(items.slice(0, most)), n: items.length - most }) : list(items));

/** O de um perfil novo, antes de qualquer escolha. */
export const FINGERPRINT: Fingerprint = {
  seed: 0, userAgent: null, timezoneSource: 'proxy', timezone: null, languageSource: 'proxy', languages: [], geoSource: 'proxy', latitude: null, longitude: null, webrtc: 'proxy',
  cpuCores: null, memoryGb: null, webglVendor: null, webglRenderer: null, canvasNoise: true, audioNoise: true,
};
/** O que vai para o núcleo ao criar. Sem "definir agora", o que ficou nos campos da identidade não vale: só o lugar foi escolhido. */
export function toCreate(how: NewIdentity, fp: Fingerprint): Fingerprint {
  const { timezoneSource, languageSource, languages, geoSource, latitude, longitude, webrtc } = fp;
  // O Enter cria sem sair do campo, que é quando o fuso ganha as maiúsculas certas.
  const place = { timezoneSource, timezone: fp.timezone && zoneName(fp.timezone), languageSource, languages, geoSource, latitude, longitude, webrtc };
  return { ...(how === 'given' ? fp : FINGERPRINT), ...place };
}

/** Cada um dos perfis criados juntos se mostra diferente. Sem as variações, a assinatura não chega aos sites, e o Firefox não a usa. */
export const ownSignature = (fp: Fingerprint, firefox: boolean) => !firefox && fp.canvasNoise && fp.audioNoise;

/** O sino não espera a notificação: com o app fechado na hora, ela ainda não saiu. */
export const isDue = (r: Reminder, now = new Date()) => r.notified || new Date(r.againAt ?? r.at) <= now;

/** O que ficou pela metade no editor: a aba em que está e o que dizer. */
export function unfinished(p: Pick<Profile, 'reminder'> & { fingerprint: Pick<Fingerprint, 'timezoneSource' | 'timezone'> }, cookies: string): ['Localização' | 'Cookies' | 'Geral', string] | null {
  if (zoneLost(p.fingerprint)) return ['Localização', t('O fuso {zone} não existe. Escolha um da lista.', { zone: p.fingerprint.timezone ?? '' })];
  if (cookies.trim()) return ['Cookies', t('Os cookies colados ainda não foram importados. Clique em Importar ou apague o texto.')];
  if (p.reminder && !p.reminder.at) return ['Geral', t('Falta a data do lembrete. Complete a data ou clique em Tirar.')];
  return null;
}

/** Os abertos em que dá para gravar: os sem janela ficam de fora. */
export const recordable = (running: Pick<Running, 'profileId' | 'headless'>[]) => new Set(running.filter((r) => !r.headless).map((r) => r.profileId));
/** O perfil em que a gravação começa: o primeiro aberto na ordem da lista ou, sem nenhum, o primeiro dela. */
export const firstToRecord = (profiles: Pick<Profile, 'id'>[], open: Set<string>) => (profiles.find((p) => open.has(p.id)) ?? profiles[0])?.id ?? '';

export interface BackupInfo { path: string; bytes: number; profiles: number; partial: string[]; leftOut: string[] }
/** O que entrou no backup e, se for o caso, quem ficou de fora ou incompleto. */
export function backupText(i: BackupInfo, size: string) {
  const extra = i.partial.length > 0 && t('Abertos ou com arquivos que não puderam ser lidos: {list}. Feche-os e faça outro para uma cópia completa.', { list: list(i.partial) });
  const out = i.leftOut.length > 0 && t('Ficaram de fora, por serem locais: {list}.', { list: list(i.leftOut) });
  return sentences(plural(i.profiles, 'Backup de {n} perfil salvo ({size}).', 'Backup de {n} perfis salvo ({size}).', { size }), out, extra);
}
