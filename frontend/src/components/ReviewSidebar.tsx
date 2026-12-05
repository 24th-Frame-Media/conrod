import type { ReactNode } from 'react';
import { LABELS, STAR_STEPS, labelName, starLabel, type ShowOption } from '../lib/sideFilters.mjs';
import type { ReviewView } from '../screens/Review';
import type { Filters } from '../lib/review';
import { InSide, InSideTop } from './ShellSlots';
import { SideSection } from './SideSection';
import { t } from '../lib/i18n.mjs';

import { tx } from '../lib/i18n.mjs';
type Props = {
  view: ReviewView; onView: (view: ReviewView) => void;
  filters: Filters; patch: (patch: Partial<Filters>) => void;
  show: readonly ShowOption[]; showCounts: Record<string, number>;
  starCounts: Record<number, number>;
  labelCounts: Record<string, number>;
  /** The Facets sections, passed in because they own the shoot-type rules. */
  facets: ReactNode;
};

const MODES: { id: ReviewView; label: string; key: string }[] = [
  { id: 'grid', label: tx('Grid'), key: 'G' }, { id: 'loupe', label: tx('Loupe'), key: 'E' }, { id: 'compare', label: tx('Compare'), key: 'C' },
];

/** What Review puts in the sidebar: the mode tabs on top, then Show, Stars, Colour label and the facets. */
export function ReviewSidebar({ view, onView, filters, patch, show, showCounts, starCounts, labelCounts, facets }: Props) {
  return (
    <>
      <InSideTop>
        <div className="mode-tabs" role="tablist" aria-label={t("View")}>
          {MODES.map((m) => (
            <button key={m.id} type="button" role="tab" aria-selected={view === m.id} className={`mode-tab${view === m.id ? ' on' : ''}`} onClick={() => onView(m.id)} title={t('{mode} ({key})', { mode: t(m.label), key: m.key })}>
              {t(m.label)}<kbd>{m.key}</kbd>
            </button>
          ))}
        </div>
      </InSideTop>
      <InSide>
        <SideSection id="show" title={t("Show")}>
          {show.map((o) => (
            <button key={o.id} type="button" className={`side-row${filters.view === o.id ? ' on' : ''}${o.id === 'keepers' ? ' keepers' : ''}`} aria-pressed={filters.view === o.id}
              title={o.hint ? t(o.hint) : undefined} onClick={() => patch({ view: o.id as Filters['view'] })}>
              <span className="side-row-label">{t(o.label)}</span>
              <span className="side-count">{(showCounts[o.id] ?? 0).toLocaleString()}</span>
            </button>
          ))}
        </SideSection>
        <SideSection id="stars" title={t("Stars")}>
          <div className="chip-grid">
            {STAR_STEPS.map((n) => (
              <button key={n} type="button" className={`side-chip${filters.minStars === n ? ' on' : ''}`} aria-pressed={filters.minStars === n} title={n === 5 ? t('Five stars') : n === 0 ? t('Any rating') : t('{stars} stars or more', { stars: n })}
                onClick={() => patch({ minStars: n })}>
                {n === 0 ? t('Any') : starLabel(n)}{n > 0 && <span className="chip-star" aria-hidden="true">{'\u2605'}</span>}<span className="side-count">{(starCounts[n] ?? 0).toLocaleString()}</span>
              </button>
            ))}
          </div>
        </SideSection>
        <SideSection id="label" title={t("Colour label")} defaultOpen={false}>
          {LABELS.map((l) => {
            const on = filters.label === l;
            const n = labelCounts[l] ?? 0;
            return (
              <button key={l} type="button" className={`side-row${on ? ' on' : ''}`} aria-pressed={on} disabled={n === 0 && !on}
                title={n === 0 ? t('No photo carries the {label} label yet', { label: t(labelName(l)) }) : undefined} onClick={() => patch({ label: on ? null : l })}>
                <span className="label-dot" style={{ background: `var(--label-${l})` }} aria-hidden="true" />
                <span className="side-row-label">{t(labelName(l))}</span>
                <span className="side-count">{n.toLocaleString()}</span>
              </button>
            );
          })}
        </SideSection>
        {facets}
      </InSide>
    </>
  );
}
