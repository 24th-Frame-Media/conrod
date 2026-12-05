/* What the inspector's head says about a frame, in plain words. Pure, so node --test can pin it. */
import { shotRows } from './shot.mjs';
import { t } from './i18n.mjs';

const text = (v) => (typeof v === 'string' && v.trim() !== '' ? v.trim() : null);

/** The car as a title: "#17 Ford Mustang GT", else the make and model, else the plate, else the file name. */
export function carTitle({ number, vehicle, plate }, file) {
  const n = text(number);
  const v = text(vehicle);
  if (n && v) return `#${n} ${v}`;
  if (v) return v;
  if (n) return `#${n}`;
  return text(plate) ?? file;
}

/** The line under the title: team, colour and plate, whichever were read. */
export function carDetail({ team, colour, plate, vehicle }) {
  const parts = [text(team), text(colour), vehicle ? text(plate) : null].filter(Boolean);
  return parts.join(' · ');
}

/** "Frame 2 of 5" inside a burst, "Burst 3 of 13" for where the burst sits; empty for a frame on its own. */
export function positionLine({ index, size, burst, bursts }) {
  const parts = [];
  if (bursts > 0 && burst > 0) parts.push(t('Burst {burst} of {bursts}', { burst: burst.toLocaleString(), bursts: bursts.toLocaleString() }));
  if (size > 1 && index >= 0) parts.push(t('frame {index} of {size}', { index: index + 1, size }));
  return parts.join(', ');
}

/** The camera line (body, lens, settings) and the date, from the frame's shot rows. */
export function shotLines(frame) {
  const rows = new Map(shotRows(frame).map((r) => [r.label, r.value]));
  const camera = [rows.get('Camera'), rows.get('Lens')].filter(Boolean).join(' · ');
  const settings = [rows.get('Focal length'), rows.get('Shutter'), rows.get('Aperture'), rows.get('ISO') ? `ISO ${rows.get('ISO')}` : null].filter(Boolean).join(' · ');
  return { camera, settings, taken: rows.get('Taken') ?? '' };
}

/** "Measured" until a person sets the stars, then "By hand". */
export const starSource = (frame) => (frame?.manual_stars != null ? t('By hand') : t('Measured'));
