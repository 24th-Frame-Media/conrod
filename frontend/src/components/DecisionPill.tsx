import { applyDecision } from '../lib/decisions.mjs';
import { Icon } from './basics';
import type { Frame, MarkValues } from '../lib/types';
import { t } from '../lib/i18n.mjs';

/**
 * Two mutually exclusive segments on a frame cell: ✓ keeps, × culls. Both clicks stop at the pill, so they never
 * open the photo or change the focused frame; clicking the segment that is already on clears that flag.
 */
export function DecisionPill({ frame, onDecide, className }: {
  frame: Frame;
  onDecide: (values: MarkValues) => void;
  className?: string;
}) {
  const kept = Boolean(frame.picked);
  const culled = Boolean(frame.rejected);
  return (
    <span className={`decision-pill${className ? ` ${className}` : ''}`} role="group" aria-label={t("Keep or cull this photo")}
      onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
      <button type="button" className={`decision-seg keep${kept ? ' on' : ''}`} aria-pressed={kept}
        aria-label={kept ? t('Kept. Click to clear') : t('Keep this photo')}
        title={kept ? t('Kept (P). Click again to clear') : t('Keep this photo (P)')}
        onClick={(e) => { e.stopPropagation(); onDecide(kept ? { picked: false } : applyDecision(frame, 'keep')); }}>
        <Icon name="check" size={12} />
      </button>
      <button type="button" className={`decision-seg cull${culled ? ' on' : ''}`} aria-pressed={culled}
        aria-label={culled ? t('Culled. Click to clear') : t('Cull this photo')}
        title={culled ? t('Culled (X). Click again to clear') : t('Cull this photo (X)')}
        onClick={(e) => { e.stopPropagation(); onDecide(culled ? { rejected: false } : applyDecision(frame, 'cull')); }}>
        <Icon name="x" size={12} />
      </button>
    </span>
  );
}
