import type { Data, Engine } from './types';

const RANK: Engine['kind'][] = ['brave', 'chromium', 'edge', 'chrome', 'firefox'];
/** Motor que o perfil vai usar. Mesma regra de `engines::resolve` no núcleo. */
export function engineFor({ engines, missingEngines, settings }: Data, id: string | null): Engine | undefined {
  if (id) return engines.find((e) => e.id === id);
  const here = engines.filter((e) => !missingEngines.includes(e.id));
  return here.find((e) => e.id === settings.defaultEngineId) ?? here.sort((a, b) => RANK.indexOf(a.kind) - RANK.indexOf(b.kind))[0];
}
