// O que a tela de proxies decide. Sem React nem Tauri, para ui/test conferir as regras sem abrir a tela.
import { t } from './lang.ts';
import type { Profile, Proxy } from './types';

/** Os que dá para apagar e os que ficam, com os nomes de quem os usa. O núcleo também conta os perfis da lixeira, que a lista não mostra. */
export function removable<P extends Pick<Proxy, 'id'>>(proxies: P[], profiles: Pick<Profile, 'name' | 'proxyId' | 'deletedAt'>[]) {
  const all = proxies.map((proxy) => ({ proxy, users: profiles.filter((x) => x.proxyId === proxy.id).map((x) => (x.deletedAt ? t('{name} (na lixeira)', { name: x.name }) : x.name)) }));
  return { free: all.filter((x) => !x.users.length).map((x) => x.proxy), used: all.filter((x) => x.users.length) };
}
