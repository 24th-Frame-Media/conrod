import { useSyncExternalStore } from 'react';
import { getLocale, subscribe } from './i18n.mjs';

export * from './i18n.mjs';

/**
 * The current locale as React state: a screen that calls this rerenders when the
 * language changes, and so does everything it renders. The store itself lives in
 * i18n.mjs so plain node tests can use t()/tn() without a bundler.
 */
export function useLocale(): string {
  return useSyncExternalStore(subscribe, getLocale, getLocale);
}
