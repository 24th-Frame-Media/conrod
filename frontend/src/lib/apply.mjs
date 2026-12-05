/*
 * What Conrod applies to an album without being asked, in Review's words.
 * Pure, so `node --test` imports it without a DOM.
 */
import { t } from './i18n.mjs';

const colour = (label) => {
  const name = typeof label === 'string' ? label.trim() : '';
  return name === '' || name.toLowerCase() === 'none' ? null : name;
};

/** "Stars and Blue picks are applied when the scan finishes." and its two siblings. */
export function applyLine({ autoApply, status, pickLabel } = {}) {
  if (autoApply === false) {
    return t('Stars and picks are not applied automatically');
  }
  const name = colour(pickLabel);
  const what = name ? t('Stars and {colour} picks', { colour: name }) : t('Stars');
  if (status === 'done') return t('{what} applied to the files', { what });
  if (status === 'done_errors') return t('{what} are applied when the frames that failed are read', { what });
  return t('{what} are applied when the scan finishes', { what });
}
