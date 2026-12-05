import { useCallback, useEffect, useRef, useState } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { engine, inTauri } from '../lib/api';
import { prefetchIds } from '../lib/prefetch.mjs';
import { useToast } from './toast';

export type Runner = <T>(work: () => Promise<T>) => Promise<T | undefined>;

/** The running app's version, or null until Tauri answers (and always null outside Tauri). */
export function useAppVersion(): string | null {
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    if (inTauri) void getVersion().then(setVersion);
  }, []);
  return version;
}

/** Runs engine work; a failure becomes an error toast instead of an unhandled rejection. */
export function useRun(): Runner {
  const toast = useToast();
  return useCallback(async <T,>(work: () => Promise<T>) => {
    try { return await work(); } catch (e) { toast(String(e), { tone: 'error' }); return undefined; }
  }, [toast]);
}

/** A boolean remembered per viewer; storage can be blocked, so it degrades to plain state. */
export function useLocalFlag(key: string, initial: boolean): [boolean, (v: boolean | ((p: boolean) => boolean)) => void] {
  const [value, setValue] = useState<boolean>(() => {
    try { const raw = localStorage.getItem(key); return raw == null ? initial : raw === '1'; } catch { return initial; }
  });
  useEffect(() => { try { localStorage.setItem(key, value ? '1' : '0'); } catch { /* not persisted */ } }, [key, value]);
  return [value, setValue];
}

/** Preview paths already pulled this visit, by image id: a warm frame costs no engine call and no wait.
    Capped, so a long cull session cannot grow it without bound. */
const previews = new Map<number, string>();
const PREVIEW_KEEP = 48;

function rememberPreview(id: number, path: string): void {
  previews.delete(id);
  previews.set(id, path);
  while (previews.size > PREVIEW_KEEP) {
    const oldest = previews.keys().next().value;
    if (oldest == null) break;
    previews.delete(oldest);
  }
}

/** The full-size preview path of one frame, or null while it is being pulled. A path warmed ahead of the
    arrows is returned on the first render, so stepping onto a prefetched frame never shows the waiting state. */
export function usePreview(imageId: number | null, run: Runner): string | null {
  const [shot, setShot] = useState<{ id: number; path: string } | null>(null);
  useEffect(() => {
    let live = true;
    if (imageId == null) return;
    const cached = previews.get(imageId);
    if (cached) { setShot({ id: imageId, path: cached }); return; }
    setShot(null);
    void run(async () => {
      const p = await engine.preview(imageId);
      rememberPreview(imageId, p);
      if (live) setShot({ id: imageId, path: p });
    });
    return () => { live = false; };
  }, [imageId, run]);
  if (imageId == null) return null;
  if (shot?.id === imageId) return shot.path;
  return previews.get(imageId) ?? null;
}

/**
 * Warm the previews around the focused frame: the next three, then the previous three, plus any other compare
 * panes. One at a time after a short pause, so the current frame is never queued behind six decodes, and a new
 * frame cancels what is left of the queue. A failure stays quiet: the frame itself reports its own.
 */
export function usePrefetchPreviews(
  order: readonly { id: number }[],
  currentId: number | null,
  also: readonly (number | null)[] = [],
  enabled = true,
): void {
  const alsoKey = also.filter((id): id is number => id != null).join(',');
  useEffect(() => {
    if (!enabled || currentId == null) return;
    const queue = prefetchIds(order.map((f) => f.id), currentId, {
      cached: new Set(previews.keys()),
      also: alsoKey ? alsoKey.split(',').map(Number) : [],
    });
    if (!queue.length) return;
    let live = true;
    // A pause, not a wait on the current frame: twenty quick arrows must not queue decodes for frames already behind.
    const timer = window.setTimeout(() => {
      void (async () => {
        for (const id of queue) {
          if (!live) return;
          if (previews.has(id)) continue;
          try { rememberPreview(id, await engine.preview(id)); } catch { /* the frame reports its own error */ }
        }
      })();
    }, 160);
    return () => { live = false; window.clearTimeout(timer); };
  }, [order, currentId, alsoKey, enabled]);
}

const PHOTO = /\.(cr2|cr3|crw|nef|arw|dng|raf|orf|rw2|jpe?g|png|tiff?|heic)$/i;

/** True while a file drag is over the window; calls onDrop with the folder that was dropped. */
export function useFolderDrop(onDrop: (folder: string) => void): boolean {
  const [over, setOver] = useState(false);
  const latest = useRef(onDrop);
  useEffect(() => { latest.current = onDrop; });
  useEffect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    let dead = false;
    void getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === 'enter' || p.type === 'over') setOver(true);
      else if (p.type === 'leave') setOver(false);
      else {
        setOver(false);
        const path = p.paths[0];
        // A photo dropped instead of its folder means "that folder".
        if (path) latest.current(PHOTO.test(path) ? path.replace(/[\\/][^\\/]+$/, '') : path);
      }
    }).then((u) => { if (dead) u(); else off = u; });
    return () => { dead = true; off?.(); };
  }, []);
  return over;
}
