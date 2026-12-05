import { PROFILE_GROUPS, profileParent } from '../lib/types';
import { t, tx } from '../lib/i18n.mjs';

const KNOWN = new Set(PROFILE_GROUPS.flatMap((g) => [g.id, ...g.children.map((c) => c.id)]));

type Props = { value: string; onChange: (profile: string) => void; id?: string; label?: string };

/** The one shoot-type control: every preset in one list, grouped. Used by the import sheet and the album's shoot settings. */
export function ShootTypeSelect({ value, onChange, id, label = tx('Shoot type') }: Props) {
  const current = KNOWN.has(value) ? value : profileParent(value);
  const group = PROFILE_GROUPS.find((g) => g.id === profileParent(current));
  const chosen = PROFILE_GROUPS.flatMap((g) => g.children).find((child) => child.id === current);
  // A chosen type never borrows its group's hint: "Meet (Bikes)" under Vehicles is not about trucks.
  const hint = chosen ? chosen.hint : group?.hint;
  return (
    <div className="shoot-type">
      <select id={id} aria-label={t(label)} value={current} onChange={(e) => onChange(e.target.value)}>
        {PROFILE_GROUPS.map((g) => (
          <optgroup key={g.id} label={t(g.title)}>
            {/* Auto is its own state, not a group general preset, so it is named plainly. */}
            {g.children.length === 0
              ? <option value={g.id}>{t(g.title)}</option>
              : <option value={g.id}>{g.generalTitle ? t(g.generalTitle) : t('{group} · general', { group: t(g.title) })}</option>}
            {g.children.map((child) => <option key={child.id} value={child.id}>{t('{group} · {type}', { group: t(g.title), type: t(child.title) })}</option>)}
          </optgroup>
        ))}
      </select>
      {hint && <small className="muted">{t(hint)}</small>}
    </div>
  );
}
