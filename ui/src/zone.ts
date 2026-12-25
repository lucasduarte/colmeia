// O fuso escrito à mão no perfil.
import type { Fingerprint } from './types';

export const ZONES = Intl.supportedValuesOf('timeZone');
/** O navegador só aplica o nome com as maiúsculas certas. */
export const zoneExists = (text: string) => { try { return !/^[+-]/.test(text) && !!new Intl.DateTimeFormat('en', { timeZone: text }); } catch { return false; } };
/** O navegador só aceita as maiúsculas certas, e nomes como US/Eastern não estão na lista. */
export const zoneName = (text: string) => {
  const name = text.trim();
  return ZONES.find((z) => z.toLowerCase() === name.toLowerCase()) ?? (name && zoneExists(name) ? new Intl.DateTimeFormat('en', { timeZone: name }).resolvedOptions().timeZone : name);
};
/** O perfil pede um fuso que não existe. */
export const zoneLost = (fp: Pick<Fingerprint, 'timezoneSource' | 'timezone'>) => fp.timezoneSource === 'custom' && !!fp.timezone?.trim() && !zoneExists(zoneName(fp.timezone));
