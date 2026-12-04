import { useCallback, useEffect, useRef, useState } from 'react';

/** True once nothing has moved for `ms`; `wake` (call it on pointer movement) brings the overlays back. */
export function useIdle(ms: number) {
  const [idle, setIdle] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const wake = useCallback(() => {
    setIdle(false);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setIdle(true), ms);
  }, [ms]);
  useEffect(() => { wake(); return () => window.clearTimeout(timer.current); }, [wake]);
  return { idle, wake };
}
