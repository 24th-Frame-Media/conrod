import { useEffect } from 'react';
import { asset } from '../lib/api';
import { facetsFor, tabsWithData, type FacetKind } from '../lib/facets.mjs';
import { facetText } from '../lib/sideFilters.mjs';
import type { FacetItem } from '../lib/review';
import type { Facet } from '../lib/types';
import { SideSection } from './SideSection';
import { t, tx } from '../lib/i18n.mjs';

type Props = { preset: string; overrides?: Record<string, boolean>; facets: Record<FacetKind, FacetItem[]>; facet: Facet | null; onPick: (facet: Facet | null) => void };

const TITLES: Record<FacetKind, string> = { number: tx('Numbers'), plate: tx('Plates'), make: tx('Makes'), team: tx('Teams'), person: tx('People'), subject: tx('Subjects'), moment: tx('Moments') };
const EMPTY: Record<FacetKind, string> = {
  number: tx('No race numbers read yet'), plate: tx('No plates read yet'), make: tx('No makes read yet'), team: tx('No teams read yet'),
  person: tx('No people found yet. Turn on people for this album'), subject: tx('No subjects found yet'), moment: tx('No moments spotted yet'),
};

/** What this kind of shoot can be browsed by, one sidebar section per kind that has entries in the album. Pick one to narrow the grid to it. */
export function Facets({ preset, overrides = {}, facets, facet, onPick }: Props) {
  const allowed = facetsFor(preset, overrides);
  const kinds = tabsWithData(preset, facets, overrides);
  const active = facet && allowed.includes(facet.kind) ? facet : null;
  // A filter that this preset no longer offers would hide frames with no way to clear it.
  useEffect(() => { if (facet && !allowed.includes(facet.kind)) onPick(null); });

  if (!allowed.length) return null;
  // A person is shown by name once someone is named, else by their place in the list.
  const personLabel = (value: string) => {
    const at = facets.person.findIndex((p) => p.value === value);
    return facets.person[at]?.who || t('Person {n}', { n: at + 1 });
  };
  const label = (f: Facet) => (f.kind === 'person' ? personLabel(f.value) : facetText(f.kind, f.value));
  return (
    <>
      {kinds.map((kind) => {
        const here = active?.kind === kind ? active : null;
        return (
          <SideSection key={kind} id={`facet-${kind}`} title={t(TITLES[kind])} count={facets[kind].length} defaultOpen={kinds.length < 3 || kind === kinds[0]}
            action={here ? <button type="button" className="side-clear" title={t('Clear {facet}', { facet: label(here) })} onClick={() => onPick(null)}>{t("Clear")}</button> : undefined}>
            <ul className="facet-list">
              {facets[kind].map((item, i) => {
                const on = here?.value === item.value;
                return (
                  <li key={item.value} className={on ? 'active' : ''}>
                    <button aria-pressed={on} onClick={() => onPick(on ? null : { kind, value: item.value })}>
                      {kind === 'person' ? (
                        <>
                          {item.thumb && <img className="facet-face" src={asset(item.thumb)} alt="" />}
                          <span className="n">{item.who || t('Person {n}', { n: i + 1 })}</span>
                        </>
                      ) : (
                        <>
                          <span className="n">{t(facetText(kind, item.value))}</span>
                          <span className="who" title={item.note ? `${item.who} · ${item.note}` : item.who || undefined}>{item.who}</span>
                          {item.unsure && <span className="facet-unsure" title={item.note}>{t('Not listed')}</span>}
                        </>
                      )}
                      <span className="c">{item.count}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </SideSection>
        );
      })}
      {!kinds.length && <p className="muted facet-empty">{t(EMPTY[allowed[0]])}</p>}
    </>
  );
}
