# Conrod translation glossary

English is the source. Translators translate this file's vocabulary, never invent a
new word for a thing Conrod already names.

## Tone (from `voice_guide.md`, the rules translators must keep)

- Plain, calm, specific. A capable friend explaining what happened, not a system
  reporting a status.
- Say what is true, then what happens instead, then, only if needed, what to do.
- Never blame the photographer, never alarm. A missing thing is "not downloaded",
  "not out yet" or "skipped", never "error" or "invalid".
- Reassure with facts, not adjectives: what was kept, what was not touched.
- No hype, no "smart", no "AI-powered", no "successfully", no "please", no "oops".
  No exclamation marks, no emoji, no em dashes.
- Row and button text is 1 to 3 words. Status lines are one short clause. Hints are
  one sentence, two at most.
- Sentence case for headings, tabs, buttons, menus and labels. Brand names keep
  their capitals: Lightroom Classic, Conrod, Conrod Spotter, Conrod Decider.
- State what a failure kept: "Nothing already measured is lost."
- Use the same word for the same thing everywhere. The table below is binding.

## Words

| English | Meaning in one line |
|---|---|
| keeper | A photo Conrod suggests, or you chose, to keep. Keepers are the photos you keep; keeping is a judgement, not a deletion. |
| reject | A photo you set aside by hand. Its file is never deleted. |
| burst | Photos taken in quick succession, one press or one pan. |
| frame | One photo seen by its place in a sequence, as in "Frame 3 of 8". Not a general synonym for photo. |
| album | What one import becomes in the Library. |
| shoot | The event and its kind: "Shoot type", "for this shoot". Never "album type". |
| reader | A helper that reads something from a photo, such as plates or numbers. |
| Spotter | The local photo helper that finds and reads subjects. Product name, not translated. |
| Decider | The local helper that judges moments and burst peaks. Product name, not translated. |
| scan | Going through an album to measure it. "Scanning", "Resume scan". Not "analysis" or "pipeline". |
| import | Bringing a folder of photos into an album. |
| thumbnail | The small preview on a card or in the filmstrip. |
| RAW | The camera's original file. Leave as RAW. |
| preview | A saved, smaller rendering of a photo, used for speed. |
| keep / reject / star rating | The three decisions. "Star rating" is the 1 to 5 stars; "keep" and "reject" are the two flags. |
| loupe | The full-frame view of one photo. |
| filmstrip | The row of thumbnails along the bottom. |
| compare | Two or more photos side by side. |
| inspector | The panel that shows one photo's details, boxes and readings. |
| sidebar | The left column: albums, filters, activity. |
| library | The home screen listing every album. |
| review | The screen where you keep or cull, star and inspect photos. |
| culling | Choosing the best photos from a shoot. "Cull" means pick the best from a shoot, not delete. |
| sharpness | How crisp the subject is. "Soft" and "blurred" are the failures. |
| drive / hard drive | The disk the photos live on. Not "storage" in prose. |
| video memory | The graphics card's own memory. Prefer "graphics memory" in primary UI. |
| photo | A single file the photographer took. Default word everywhere. Avoid photograph, image, shot, picture. |
| number plate / plate | The plate on a vehicle. "Plates" is the short form. |

## Keys, placeholders and plurals

- `t('Read the photos')` uses the English text as the key. The catalog key is the
  same text.
- A context disambiguates one English word with two senses:
  `t('Stop', vars, 'button')` uses key `button|Stop`. Use a context only when the
  same English word needs two translations, such as Stop (button) versus Stopped
  (state), or Open (verb) versus Open (state).
- Variables are `{name}` placeholders: `t('Reading {done} of {total}', { done, total })`.
  Never split a sentence around a variable. Keep every placeholder the English has;
  the check script fails on a missing or renamed one.
- Counts use `tn(one, other, n, vars)`. Its key is `one|other`, for example
  `1 photo|{n} photos`, and its catalog value is an object of CLDR categories:
  `{"one": "1 foto", "other": "{n} fotos"}`. Add `zero`, `two`, `few` or `many`
  only where the target language needs them; `other` is the fallback.
- Leave numbers, file names, paths, hotkey letters, units (MB, GB, s, min, h),
  model ids and product names as they are. Numbers are formatted with the active
  locale by the runtime, not inside the sentence.
- Missing catalog entry, missing plural category or a broken catalog silently falls
  back to English. Never leave a blank or a key id in a catalog.
