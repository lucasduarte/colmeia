import type { Extension, Profile } from './types';

/** O mesmo que o app faz ao abrir o perfil. */
export function hasExtension(e: Extension, p: Pick<Profile, 'extensionIds' | 'excludedExtensionIds' | 'proxyId'>) {
  return p.extensionIds.includes(e.id) || (e.allProfiles && !(e.controlsProxy && p.proxyId) && !p.excludedExtensionIds.includes(e.id));
}
