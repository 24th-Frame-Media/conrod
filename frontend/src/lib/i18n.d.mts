export type LocaleCode = 'en' | 'es' | 'de' | 'fr' | 'ja' | 'pt-BR' | 'zh-Hans' | 'tr';
export type LocaleChoice = LocaleCode | 'auto';
export type Vars = Record<string, string | number>;

export const LOCALES: ReadonlyArray<{ code: LocaleCode; name: string }>;
export const LOCALE_CODES: ReadonlyArray<LocaleCode>;
export const AUTO: 'auto';
export const STORAGE_KEY: string;

export function normalizeLocale(tag: string | null | undefined): LocaleCode;
export function detectLocale(): LocaleCode;
export function subscribe(fn: () => void): () => void;
export function getLocale(): LocaleCode;
export function getLocaleChoice(): LocaleChoice;
export function setLocale(code: LocaleChoice): LocaleCode;
export function interpolate(text: string, vars?: Vars): string;
export function keyFor(text: string, context?: string): string;
export function pluralKeyFor(one: string, other: string, context?: string): string;
export function tx(text: string): string;
export function t(text: string, vars?: Vars, context?: string): string;
export function tn(one: string, other: string, n: number, vars?: Vars, context?: string): string;
export function fmtNumber(n: number, options?: Intl.NumberFormatOptions): string;
export function fmtDate(value: Date | number, options?: Intl.DateTimeFormatOptions): string;
export function listFormat(items: readonly string[]): string;
export function fmtDuration(seconds: number): string;
export function __setCatalogForTests(code: LocaleCode, catalogValue: Record<string, unknown>): void;
