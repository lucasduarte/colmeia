import { HardDrive } from 'lucide-react';
import { t } from './lang';
import type { Local, Profile } from './types';

const NAMES: Record<string, string> = { chrome: 'Chrome', edge: 'Edge', brave: 'Brave', chromium: 'Chromium' };
export const browserOf = (l: Local) => NAMES[l.browser] ?? l.browser;

/** Mostra que o perfil é a cópia de um perfil do navegador da pessoa, feita por uma versão anterior do app. */
export function LocalTag({ p }: { p: Profile }) {
  if (!p.local) return null;
  return <span className="tag local" title={t('Perfil local: cópia de “{name}”, do {browser} deste computador. Não entra no backup.', { name: p.local.label, browser: browserOf(p.local) })}><HardDrive size={12} aria-hidden />{t('Local · {browser}', { browser: browserOf(p.local) })}</span>;
}
