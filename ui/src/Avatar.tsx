import { useEffect, useRef, useState, type CSSProperties } from 'react';
import { call } from './store';
import type { Profile } from './types';

type Face = Pick<Profile, 'id' | 'avatar' | 'color'>;

const images = new Map<string, string>();
let asked: Map<string, Face> | null = null;
let answer: Promise<void> = Promise.resolve();

const keyOf = (p: Face) => `${p.avatar || p.id} ${p.color}`;

/** Numa lista, os pedidos de todas as linhas vão juntos. */
function fetchImage(key: string, p: Face) {
  if (!asked) {
    const mine = asked = new Map();
    answer = Promise.resolve().then(async () => {
      asked = null;
      const who = [...mine.entries()] as [string, Face][];
      const list = await call<string[]>('avatars', { who: who.map(([, x]) => [x.id, x.avatar, x.color]) }).catch(() => []);
      list.forEach((image, i) => images.set(who[i][0], image));
    });
  }
  asked.set(key, p);
  return answer;
}

/** O bichinho do perfil, no hexágono da cor dele. `off` é para quem está fechado. */
export function Avatar({ p, size = 24, off, title }: { p: Face; size?: number; off?: boolean; title?: string }) {
  const key = keyOf(p);
  const [, draw] = useState(0);
  useEffect(() => {
    let here = true;
    if (!images.has(key)) fetchImage(key, p).then(() => here && draw((n) => n + 1));
    return () => { here = false; };
    // A chave já diz tudo o que muda o desenho.
  }, [key]);
  // Enquanto o novo não chega, fica o de antes.
  const last = useRef<{ id: string; src: string }>(undefined);
  const now = images.get(key);
  if (now) last.current = { id: p.id, src: now };
  const src = now ?? (last.current?.id === p.id ? last.current.src : undefined);
  return <i className={off ? 'avatar off' : 'avatar'} style={{ '--s': `${size}px`, '--c': p.color } as CSSProperties} title={title} aria-hidden={!title || undefined}>{src ? <img src={src} alt="" draggable={false} /> : <i className="hex on" />}</i>;
}
