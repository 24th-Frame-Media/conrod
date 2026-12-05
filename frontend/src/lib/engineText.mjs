// The Rust engine's user-visible English, translated through the same catalogs
// as the rest of the interface.
//
// The engine sends task labels, details, errors, start-up steps and helper
// messages as plain English. The UI prints them verbatim, so every one that a
// photographer can see goes through `engineText()` before rendering.
//
// Lookup order:
//   1. an exact phrase (the catalog key is the English text);
//   2. an ordered list of patterns for strings with a value or a tail, such as
//      "Skipped {path}", a count, or "bad.cr3: unsupported RAW";
//   3. unchanged text. Unknown never becomes blank.
//
// English is the source: for locale `en` every branch returns the English it
// was given, so the wording does not move.

import { t, tn } from './i18n.mjs';

/** Fixed engine phrases, each translated when it is asked for, not at import. */
const EXACT = {
  // Worker limits.
  'One at a time: detector sessions share one graphics context on this system.': () =>
    t('One at a time: detector sessions share one graphics context on this system.'),
  // Task-hub labels.
  'Finding photos': () => t('Finding photos'),
  'Reading capture times': () => t('Reading capture times'),
  'Loading the detector': () => t('Loading the detector'),
  'Loading face detector': () => t('Loading face detector'),
  'Judging moments': () => t('Judging moments'),
  'Grouping bursts': () => t('Grouping bursts'),
  'Picking keepers': () => t('Picking keepers'),
  'Applying stars and picks': () => t('Applying stars and picks'),
  'Saving scan result': () => t('Saving scan result'),
  'Opening library': () => t('Opening library'),
  'Indexing album': () => t('Indexing album'),
  'Identifying album': () => t('Identifying album'),
  'Grouping album': () => t('Grouping album'),
  'Removing album from library': () => t('Removing album from library'),
  'Resetting identifications': () => t('Resetting identifications'),
  'Resetting ratings': () => t('Resetting ratings'),
  'Resetting detections': () => t('Resetting detections'),
  'Resetting album': () => t('Resetting album'),
  'Resetting library': () => t('Resetting library'),
  'Clearing cache': () => t('Clearing cache'),
  'Clearing automatic culls': () => t('Clearing automatic culls'),
  'Sending verdicts to Lightroom': () => t('Sending verdicts to Lightroom'),
  'Showing finished bursts': () => t('Showing finished bursts'),
  'Scoring taste': () => t('Scoring taste'),
  'Measuring': () => t('Measuring'),
  'Loading preview': () => t('Loading preview'),
  'Identification': () => t('Identification'),
  'moments': () => t('moments'),
  'Starting the queued album': () => t('Starting the queued album'),
  'Saving scan status': () => t('Saving scan status'),
  'Saving settings': () => t('Saving settings'),
  'Checking scan result': () => t('Checking scan result'),
  'Scanning': () => t('Scanning'),
  'Identifying': () => t('Identifying'),
  'Writing XMP': () => t('Writing XMP'),
  'Installing models': () => t('Installing models'),
  'Benchmarking models': () => t('Benchmarking models'),
  'Scan stopped': () => t('Scan stopped'),
  'Stopping scan...': () => t('Stopping scan...'),
  'Album added to the scan queue': () => t('Album added to the scan queue'),

  // Fixed task details and errors.
  'Grouping similar vehicles': () => t('Grouping similar vehicles'),
  'Sorting vehicles into cars': () => t('Sorting vehicles into cars'),
  'Finding re-shot frames': () => t('Finding re-shot frames'),
  'Every frame already has a subject': () => t('Every frame already has a subject'),
  'No scanned frames to look at again': () => t('No scanned frames to look at again'),
  'Waiting for the cull lane': () => t('Waiting for the cull lane'),
  'No subjects need identification': () => t('No subjects need identification'),
  'No keepers need identification': () => t('No keepers need identification'),
  'No type suggestion: the decision model gave no opinion': () => t('No type suggestion: the decision model gave no opinion'),
  'Worker stopped unexpectedly; this operation can be retried': () => t('Worker stopped unexpectedly; this operation can be retried'),

  // The decision model's own lines (DeciderLane and the setup card).
  'Ready.': () => t('Ready.'),
  'Turned off in Settings.': () => t('Turned off in Settings.'),
  'The decision model runtime is not installed.': () => t('The decision model runtime is not installed.'),
  'Ready (developer override).': () => t('Ready (developer override).'),
  'The decision model failed.': () => t('The decision model failed.'),
  'Answering questions.': () => t('Answering questions.'),
  'Loading the decision model onto the GPU.': () => t('Loading the decision model onto the GPU.'),
  'No graphics card was found for the decision model.': () => t('No graphics card was found for the decision model.'),
  'Installing the decision model.': () => t('Installing the decision model.'),
  'Not installed yet.': () => t('Not installed yet.'),
  'The decision model is turned off.': () => t('The decision model is turned off.'),
  'The decision model files are missing.': () => t('The decision model files are missing.'),

  // Splash: start-up steps and their details.
  'Opening your library': () => t('Opening your library'),
  'Checking for unfinished scans': () => t('Checking for unfinished scans'),
  'Checking models': () => t('Checking models'),
  'Looking for ExifTool': () => t('Looking for ExifTool'),
  'Checking the graphics card': () => t('Checking the graphics card'),
  'Ready': () => t('Ready'),
  'No albums yet': () => t('No albums yet'),
  'Nothing to resume': () => t('Nothing to resume'),
  'Unfinished scans ready to resume': () => t('Unfinished scans ready to resume'),
  'Starting the download in the background': () => t('Starting the download in the background'),
  'ExifTool found': () => t('ExifTool found'),
  'Bundled with Conrod': () => t('Bundled with Conrod'),
  'Using the copy already installed': () => t('Using the copy already installed'),
  'ExifTool is missing': () => t('ExifTool is missing'),
  'Downloading it in the background': () => t('Downloading it in the background'),
  'No dedicated graphics card found': () => t('No dedicated graphics card found'),

  // Setup: model rows and reader packs.
  'Running on this PC (built-in).': () => t('Running on this PC (built-in).'),
  'On this PC (built-in).': () => t('On this PC (built-in).'),
  'On this PC (runtime installs automatically when enabled).': () => t('On this PC (runtime installs automatically when enabled).'),
  'Not available yet: no pinned source to download it from.': () => t('Not available yet: no pinned source to download it from.'),
  'Opt-in sharpness tiebreak': () => t('Opt-in sharpness tiebreak'),
  'Not trained yet.': () => t('Not trained yet.'),
  'Running on this PC.': () => t('Running on this PC.'),
  'On this PC.': () => t('On this PC.'),
  'Spotter 2B (built-in)': () => t('Spotter 2B (built-in)'),
  'Vision model (built-in)': () => t('Vision model (built-in)'),
  'Detector': () => t('Detector'),
  'Faces': () => t('Faces'),
  'Similarity': () => t('Similarity'),
  'Plates': () => t('Plates'),
  'Text (OCR)': () => t('Text (OCR)'),
  'ExifTool': () => t('ExifTool'),
  'Quality': () => t('Quality'),
  'Cars and bikes': () => t('Cars and bikes'),
  'Nothing to install': () => t('Nothing to install'),
  'The built-in general model cannot be removed.': () => t('The built-in general model cannot be removed.'),

  // Reading failures and the vision server.
  'The built-in vision server start was cancelled.': () => t('The built-in vision server start was cancelled.'),
  'Built-in vision server timed out while loading Qwen3-VL onto the GPU.': () => t('Built-in vision server timed out while loading Qwen3-VL onto the GPU.'),
  'unsupported RAW': () => t('unsupported RAW'),
  'file is not readable': () => t('file is not readable'),
  'no preview in this file': () => t('no preview in this file'),
  'could not be read': () => t('could not be read'),
};

/** Reasons that follow a file name, the only part of "<file>: <reason>" we translate. */
const REASONS = {
  'unsupported RAW': () => t('unsupported RAW'),
  'file is not readable': () => t('file is not readable'),
  'no preview in this file': () => t('no preview in this file'),
  'could not be read': () => t('could not be read'),
};

function exact(text) {
  return Object.hasOwn(EXACT, text) ? EXACT[text]() : undefined;
}

function reason(text) {
  return Object.hasOwn(REASONS, text) ? REASONS[text]() : undefined;
}

const count = (value) => Number(value);
const same = (n) => ({ n: String(n) });

/**
 * Patterns for engine text with a value or a tail. Order matters: the more
 * specific shape comes first. A rule returns a string, or null to try the next.
 */
const RULES = [
  // Start-up counts and model download states.
  [/^All (.+) are on disk$/, (m) => t('All {models} are on disk', { models: m[1] })],
  [/^(\d+) models? needs? downloading$/, (m) => tn('{n} model needs downloading', '{n} models need downloading', count(m[1]), same(count(m[1])))],
  [/^(\d+) albums?$/, (m) => tn('{n} album', '{n} albums', count(m[1]), same(count(m[1])))],
  [/^(\d+) bursts$/, (m) => (count(m[1]) === 1 ? null : tn('{n} burst', '{n} bursts', count(m[1]), same(count(m[1]))))],
  [/^Not downloaded yet \((.+) GB\)\.$/, (m) => t('Not downloaded yet ({size} GB).', { size: m[1] })],
  [/^(.+) is not available yet: no pinned source to download it from\.$/, (m) => t('{name} is not available yet: no pinned source to download it from.', { name: m[1] })],
  [/^(.+) is not available yet: its checksum is not pinned, so there is nothing trustworthy to download\.$/, (m) => t('{name} is not available yet: its checksum is not pinned, so there is nothing trustworthy to download.', { name: m[1] })],

  // Values in a fixed sentence.
  [/^Skipped (.+)$/, (m) => t('Skipped {path}', { path: m[1] })],
  [/^Not enough video memory: (.+) free, needs (.+)\.$/, (m) => t('Not enough video memory: {free} free, needs {needs}.', { free: m[1], needs: m[2] })],
  [/^Importing (.+) of (.+)$/, (m) => t('Importing {n} of {m}', { n: m[1], m: m[2] })],
  [/^Installing decision model: (.+)$/, (m) => t('Installing decision model: {name}', { name: m[1] })],
  [/^Installing (.+)$/, (m) => t('Installing {name}', { name: m[1] })],
  [/^Identify: (.+)$/, (m) => t('Identify: {reason}', { reason: engineText(m[1]) })],
  [/^Moments skipped: (.+)$/, (m) => t('Moments skipped: {why}', { why: m[1] })],
  [/^No type suggestion: the model named (.+)$/, (m) => t('No type suggestion: the model named {choice}', { choice: m[1] })],
  [/^No type suggestion: (.+) has no preset$/, (m) => t('No type suggestion: {choice} has no preset', { choice: m[1] })],
  [/^Judging moments with the (.+) backend$/, (m) => t('Judging moments with the {backend} backend', { backend: m[1] })],
  [/^Comparing bursts (\d+)\/(\d+)$/, (m) => t('Comparing bursts {index}/{total}', { index: m[1], total: m[2] })],
  [/^Suggested shoot type: (.+) \((\d+)% sure\)$/, (m) => t('Suggested shoot type: {name} ({percent}% sure)', { name: m[1], percent: m[2] })],
  [/^(.+) · album (\d+)$/, (m) => t('{kind} · album {album}', { kind: exact(m[1]) ?? m[1], album: m[2] })],
  [/^Culling \((.+), (.+)\)$/, (m) => t('Culling ({profile}, {device})', { profile: m[1], device: m[2] })],
  [/^(.+) · photo (\d+)\/(\d+)$/, (m) => t('{label} · photo {index}/{total}', { label: m[1], index: m[2], total: m[3] })],

  // Counts in a fixed sentence.
  [/^Prepared (\d+) faces for name suggestions$/, (m) => t('Prepared {n} faces for name suggestions', same(count(m[1])))],
  [/^Removed (\d+) files$/, (m) => t('Removed {n} files', same(count(m[1])))],
  [/^Reading (\d+) photos$/, (m) => t('Reading {n} photos', same(count(m[1])))],
  [/^Re-measuring (\d+) subjects$/, (m) => t('Re-measuring {n} subjects', same(count(m[1])))],
  [/^Looking at (\d+) frames again for subjects$/, (m) => t('Looking at {n} frames again for subjects', same(count(m[1])))],
  [/^Looking for faces in (.+)$/, (m) => t('Looking for faces in {path}', { path: m[1] })],
  [/^loading (\d+) photos$/, (m) => t('loading {n} photos', same(count(m[1])))],
  [/^(\d+) copies shown again$/, (m) => t('{n} copies shown again', same(count(m[1])))],
  [/^(\d+) copies of (\d+) photos hidden$/, (m) => t('{n} copies of {m} photos hidden', { n: m[1], m: m[2] })],
  [/^Comparing (\d+) photos in (\d+) groups$/, (m) => t('Comparing {n} photos in {m} groups', { n: m[1], m: m[2] })],
  [/^Measuring (\d+) frames inside the focus area \(off every detected subject\)$/, (m) => t('Measuring {n} frames inside the focus area (off every detected subject)', same(count(m[1])))],
  [/^Reading the focus area of (\d+) RAW files from their makernotes$/, (m) => t('Reading the focus area of {n} RAW files from their makernotes', same(count(m[1])))],
  [/^Reading focus points: (\d+)\/(\d+) RAW, (\d+) with a focus point$/, (m) => t('Reading focus points: {read}/{total} RAW, {with_point} with a focus point', { read: m[1], total: m[2], with_point: m[3] })],
  [/^(\d+) frames without a subject · a one-off 0.25 confidence and 2% box for this pass only$/, (m) => t('{n} frames without a subject · a one-off 0.25 confidence and 2% box for this pass only', same(count(m[1])))],
  [/^Found faces in (\d+) frames; (\d+) ready for naming$/, (m) => t('Found faces in {n} frames; {faces} ready for naming', { n: m[1], faces: m[2] })],
  [/^Matching face in (.+)$/, (m) => t('Matching face in {file}', { file: m[1] })],
  [/^Asked the (\d+) sampled frames about this shoot$/, (m) => t('Asked the {n} sampled frames about this shoot', same(count(m[1])))],
  [/^Compared (\d+) bursts for their peak$/, (m) => t('Compared {n} bursts for their peak', same(count(m[1])))],
  [/^(\d+) cars from (\d+) vehicles \((\d+) looked at for the first time\), (\d+) frames re-shot elsewhere$/, (m) => t('{groups} cars from {vehicles} vehicles ({looked} looked at for the first time), {dupes} frames re-shot elsewhere', { groups: m[1], vehicles: m[2], looked: m[3], dupes: m[4] })],

  // Finished-run summaries.
  [/^Re-scored (\d+) subjects \((\d+) changed, (\d+) kept as stored\), (\d+) photos unread, (\d+) keepers$/, (m) => t('Re-scored {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers', { subjects: m[1], changed: m[2], skipped: m[3], unread: m[4], keepers: m[5] })],
  [/^Rescanned the album: (\d+) subjects \((\d+) changed, (\d+) kept as stored\), (\d+) photos unread, (\d+) keepers$/, (m) => t('Rescanned the album: {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers', { subjects: m[1], changed: m[2], skipped: m[3], unread: m[4], keepers: m[5] })],
  [/^Judged (\d+) frames · (\d+) moments found · (\d+) keepers$/, (m) => t('Judged {judged} frames · {found} moments found · {keepers} keepers', { judged: m[1], found: m[2], keepers: m[3] })],
  [/^Picked (\d+) keepers from (\d+) frames across (\d+) passes$/, (m) => t('Picked {keepers} keepers from {frames} frames across {passes} passes', { keepers: m[1], frames: m[2], passes: m[3] })],
  [/^(\d+) keepers from (\d+) frames across (\d+) passes$/, (m) => t('{keepers} keepers from {frames} frames across {passes} passes', { keepers: m[1], frames: m[2], passes: m[3] })],
  [/^Re-measured (\d+) subjects: (\d+) changed, (\d+) kept as stored$/, (m) => t('Re-measured {subjects} subjects: {changed} changed, {skipped} kept as stored', { subjects: m[1], changed: m[2], skipped: m[3] })],
  [/^(\d+) scored · (\d+) already had one · (\d+) unreadable · (\d+) ms\/frame$/, (m) => t('{scored} scored · {skipped} already had one · {unreadable} unreadable · {ms} ms/frame', { scored: m[1], skipped: m[2], unreadable: m[3], ms: m[4] })],
  [/^(\d+) frames scored, (\d+) ms\/frame$/, (m) => t('{scored} frames scored, {ms} ms/frame', { scored: m[1], ms: m[2] })],
  [/^(\d+) scored · (\d+) ms\/frame$/, (m) => t('{scored} scored · {ms} ms/frame', { scored: m[1], ms: m[2] })],
  [/^(\d+) bursts · (\d+) moments · (\d+) keepers$/, (m) => t('{bursts} bursts · {moments} moments · {keepers} keepers', { bursts: m[1], moments: m[2], keepers: m[3] })],
  [/^(\d+) measured · (\d+) skipped · (\d+) failed · (\d+) ms\/frame$/, (m) => t('{measured} measured · {skipped} skipped · {failed} failed · {ms} ms/frame', { measured: m[1], skipped: m[2], failed: m[3], ms: m[4] })],

  // Failures: the prefix is translated, the reason or path is kept.
  [/^Could not check: (.+)$/, (m) => t('Could not check: {reason}', { reason: m[1] })],
  [/^Could not record the scan stage: (.+)$/, (m) => t('Could not record the scan stage: {reason}', { reason: m[1] })],
  [/^Could not record the stage controls: (.+)$/, (m) => t('Could not record the stage controls: {reason}', { reason: m[1] })],
  [/^Could not seed bursts from capture time: (.+)$/, (m) => t('Could not seed bursts from capture time: {reason}', { reason: m[1] })],
  [/^could not install the models: (.+)$/, (m) => t('could not install the models: {reason}', { reason: m[1] })],
  [/^could not load the detector: (.+)$/, (m) => t('could not load the detector: {reason}', { reason: m[1] })],
  [/^Decision model: (.+)$/, (m) => t('Decision model: {reason}', { reason: m[1] })],
  [/^plate read: (.+)$/, (m) => t('plate read: {reason}', { reason: m[1] })],
  [/^text read: (.+)$/, (m) => t('text read: {reason}', { reason: m[1] })],
  [/^vehicle description: (.+)$/, (m) => t('vehicle description: {reason}', { reason: m[1] })],

  // A start failure with whatever the vision server said last: keep the tail verbatim.
  [/^(.+) Server said: (.+)$/, (m) => t('{message} Server said: {tail}', { message: engineText(m[1]), tail: m[2] })],

  // "<file>: <reason>", a scan's error samples and one-off read failures.
  [/^Reading (.+): (.+)$/, (m) => {
    const why = reason(m[2]);
    return why === undefined ? null : t('Reading {file}: {reason}', { file: m[1], reason: why });
  }],
  [/^(.+): (.+)$/, (m) => {
    const why = reason(m[2]);
    return why === undefined ? null : t('{file}: {reason}', { file: m[1], reason: why });
  }],

  // Install failures from the asset downloader.
  [/^Not enough disk space for (.+): it needs (.+) free on (.+), but only (.+) is left\. Free some space and try again\.$/, (m) => t('Not enough disk space for {name}: it needs {need} free on {volume}, but only {left} is left. Free some space and try again.', { name: m[1], need: m[2], volume: m[3], left: m[4] })],
  [/^the download does not match the checksum \(got (.+), expected (.+)\)$/, (m) => t('The download does not match the checksum (got {got}, expected {sha256})', { got: m[1], sha256: m[2] })],
  [/^the download does not match its checksum \(got (.+), expected (.+)\)$/, (m) => t('The download does not match its checksum (got {got}, expected {sha256})', { got: m[1], sha256: m[2] })],
];

/** Translate one engine string for the current locale; unknown text is returned as it is. */
export function engineText(text) {
  const input = String(text ?? '');
  if (!input) return input;
  const found = exact(input);
  if (found !== undefined) return found;
  for (const [pattern, build] of RULES) {
    const match = pattern.exec(input);
    if (!match) continue;
    const out = build(match);
    if (out !== null && out !== undefined) return out;
  }
  return input;
}
