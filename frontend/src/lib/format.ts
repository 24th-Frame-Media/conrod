import type { Job } from './types';
import { fmtDate, fmtNumber, t, tn } from './i18n.mjs';

export const etaText = (seconds: number | null | undefined): string =>
  seconds == null ? '' : seconds < 90 ? t('~{seconds}s left', { seconds: Math.ceil(seconds) }) : seconds < 5400 ? t('~{minutes} min left', { minutes: Math.ceil(seconds / 60) }) : t('~{hours} h left', { hours: (seconds / 3600).toFixed(1) });
export const words = (key: string): string => key.replaceAll('_', ' ');
export const pct = (done: number, total: number): number => (total > 0 ? Math.min(100, Math.round((done * 100) / total)) : 0);
export const shortDate = (unix: number): string => fmtDate(unix * 1000);
export const plural = (n: number, one: string, many = `${one}s`): string => t('{count} {noun}', { count: fmtNumber(n), noun: t(n === 1 ? one : many) });

/** ` · 3 copies hidden` for an album whose byte-identical copies are collapsed, and nothing when there are none. */
export const hiddenCopies = (copies?: number): string => (copies ? t(' · {copies} hidden', { copies: plural(copies, 'copy', 'copies') }) : '');

/** The one-line state of an album, in the words the Python home screen uses for its cover. */
export function jobState(job: Job): string {
  if (job.status === 'done') return t('Ready to review');
  if (job.status === 'done_errors') return t('Ready to review · {photos} could not be read', { photos: plural(job.errors ?? 0, 'photo') });
  if (job.status === 'indexed') return t('Indexed · ready to cull');
  if (job.status === 'scanning') return t('Scanning {percent}%', { percent: pct(job.done, job.total) });
  // Waiting its turn, or left waiting by a restart: the scan starts by hand.
  if (job.status === 'queued') return t('Not started');
  if (job.status === 'stopped' || job.status === 'incomplete') return t('Stopped at {percent}%', { percent: pct(job.done, job.total) });
  return job.done < job.total ? t('In progress {percent}%', { percent: pct(job.done, job.total) }) : job.status;
}

/** "Queued · 2nd in line" for an album at `position` in the waiting list (0 = starts next). */
export function queueLabel(position: number): string {
  const n = position + 1;
  const suffix = n % 100 >= 11 && n % 100 <= 13 ? 'th' : (['th', 'st', 'nd', 'rd'][n % 10] ?? 'th');
  return t('Queued · {position} in line', { position: `${n}${suffix}` });
}

/** A stable, muted cover tint per album so the wall of cards is not one grey. */
export const coverTint = (id: number): string => `linear-gradient(135deg, hsl(${(id * 47) % 360} 32% 15%), hsl(${(id * 47 + 40) % 360} 38% 21%))`;
