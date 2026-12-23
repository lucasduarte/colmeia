import { useEffect, useRef, useState } from 'react';
import { call } from './store';
import type { Photo, Profile, Running } from './types';

export type Open = { p: Profile; s: Running };

const FRONT_MS = 1500, BACK_MS = 700, BACK_AT_ONCE = 4;
const rest = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** `images` por aba, vazio quando ela não respondeu; `front` é a aba da frente de cada perfil. */
interface Photos { images: Record<string, string | null>; front: Record<string, string> }

/**
 * Miniaturas renovadas enquanto a tela estiver aberta. As abas da frente vêm sempre; com `all`, as de trás
 * vêm em rodízio, para o trabalho dos navegadores não crescer com a quantidade de abas.
 */
export function usePhotos(open: Open[], { width = 480, all = false, paused = false } = {}): Photos {
  const [photos, setPhotos] = useState<Photos>({ images: {}, front: {} });
  const last = useRef({ open, width });
  last.current = { open, width };
  useEffect(() => {
    if (paused) return;
    let on = true;
    let front: Photos['front'] | null = null;
    const taken = new Map<string, { at: number; url: string }>();
    const take = async (targets: string[] | null) => {
      const list = await call<Photo[]>('photos', { targets, width: last.current.width }).catch(() => []);
      if (!on) return;
      if (!targets) front = { ...front, ...Object.fromEntries(list.map((x) => [x.profileId, x.targetId])) };
      const tabs = new Set(last.current.open.flatMap(({ s }) => s.pages.map((t) => t.targetId)));
      // Uma aba que não respondeu fica com a última imagem dela.
      setPhotos((old) => ({
        front: { ...old.front, ...front },
        images: Object.fromEntries(Object.entries({ ...old.images, ...Object.fromEntries(list.map((x) => [x.targetId, x.image ?? old.images[x.targetId] ?? null])) }).filter(([id]) => tabs.has(id))),
      }));
    };
    const back = async () => {
      if (!front) return;
      const shown = new Set(Object.values(front));
      // Primeiro as que ainda não têm foto ou mudaram de endereço; depois, a foto mais antiga.
      const age = (t: { targetId: string; url: string }) => { const x = taken.get(t.targetId); return x?.url === t.url ? x.at : 0; };
      const next = last.current.open.flatMap(({ s }) => s.pages).filter((t) => !shown.has(t.targetId)).sort((a, b) => age(a) - age(b)).slice(0, BACK_AT_ONCE);
      next.forEach((t) => taken.set(t.targetId, { at: Date.now(), url: t.url }));
      if (next.length) await take(next.map((t) => t.targetId));
    };
    const repeat = async (step: () => Promise<void>, ms: number) => { while (on) { await step(); await rest(ms); } };
    repeat(() => take(null), FRONT_MS);
    if (all) repeat(back, BACK_MS);
    return () => { on = false; };
  }, [all, paused]);
  return photos;
}

/** Uma aba só, grande e renovada mais vezes. */
export function usePhoto(target: string, width: number) {
  const [image, setImage] = useState<{ target: string; image: string } | null>(null);
  useEffect(() => {
    let on = true;
    (async () => {
      while (on) {
        const [x] = await call<Photo[]>('photos', { targets: [target], width }).catch(() => []);
        if (on && x?.image) setImage({ target, image: x.image });
        await rest(300);
      }
    })();
    return () => { on = false; };
  }, [target, width]);
  return image?.target === target ? image.image : null;
}

export const jpeg = (image: string) => `data:image/jpeg;base64,${image}`;
