import { Puzzle } from 'lucide-react';
import { useEffect, useState } from 'react';
import { call } from './store';
import type { Extension } from './types';

export { hasExtension } from './extension';

const icons = new Map<string, Promise<string | null>>();

/** O ícone que a própria extensão traz. */
export function ExtensionIcon({ e }: { e: Extension }) {
  const key = `${e.id}-${e.stamp}`;
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let here = true;
    if (!icons.has(key)) icons.set(key, call<string | null>('extension_icon', { id: e.id }).catch(() => null));
    icons.get(key)!.then((s) => here && setSrc(s));
    return () => { here = false; };
  }, [key, e.id]);
  return <span className="ext-icon" aria-hidden>{src ? <img src={src} alt="" onError={() => setSrc(null)} /> : <Puzzle size={18} />}</span>;
}
