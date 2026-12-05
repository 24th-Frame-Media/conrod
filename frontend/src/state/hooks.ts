import { useCallback, useEffect, useRef, useState } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { engine, inTauri } from '../lib/api';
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

/**
 * The full-size preview path of one frame, or null while it is being pulled.
 * One request is in flight at a time: moving the selection again while a slow
 * preview is decoding only remembers the newest frame, then pulls that one when
 * the current request finishes. Without this, holding an arrow key queued a
 * request per frame, and the decoder worked through a burst after the user
 * had already moved on.
 */
export function usePreview(imageId: number | null, run: Runner): string | null {
  const [path, setPath] = useState<string | null>(null);
  const wanted = useRef<number | null>(imageId);
  const inFlight = useRef(false);
  const alive = useRef(true);
  const pullRef = useRef<() => void>(() => {});

  // The pull loop reads the newest wanted id at call time, so a result that
  // arrives after the selection moved is dropped, not painted on the wrong frame.
  useEffect(() => {
    pullRef.current = () => {
      if (inFlight.current) return;
      const target = wanted.current;
      if (target == null) return;
      inFlight.current = true;
      void run(async () => engine.preview(target)).then((p) => {
        if (alive.current && wanted.current === target) setPath(p ?? null);
      }).finally(() => {
        inFlight.current = false;
        if (alive.current && wanted.current != null && wanted.current !== target) pullRef.current();
      });
    };
  }, [run]);

  useEffect(() => {
    wanted.current = imageId;
    setPath(null);
    if (imageId != null) pullRef.current();
  }, [imageId]);

  useEffect(() => () => { alive.current = false; wanted.current = null; }, []);
  return path;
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
