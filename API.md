# Native command API

The Slint window dispatches through its bridge (`crates/conrod-ui/src/bridge/`), calling the same
`command` actions with the same `{action, args}` shape. The CLI uses the same API:
`conrod-cli command ACTION '{"jobId":1}'`. Actions are snake_case; arguments are
camelCase except settings and known-vehicle records, which keep Python field names.
Missing or null `args` becomes `{}`. IDs must be positive. Errors reject with a readable string.
Commands returning `operation` run in the background. Their `task` is the id of their row in
`status.tasks`, which says how they end; cancel them with `cancel_operation`. CLI commands wait for completion and exit nonzero if a task fails.

| Action | Arguments | Result / behavior |
|---|---|---|
| bootstrap | none | settings, jobs, models, status |
| startup_status | none | the start-up splash state: `step` and `label` (the running step, or `ready`), `detail`, `model`, `error`, `done` / `total`, `ready`, and `completed` (one record per finished step: `step`, `label`, `detail`, `model`, `error`, `ms`). Steps are library, unfinished albums, models, ExifTool, and graphics card |
| health | none | Model rows plus VLM availability; Ollama model lookup has a four-second timeout |
| status | none | revision, tasks, log, activeJob, operations, queue (albums waiting their turn, first to run first), scan (the running scan's live summary) |
| scan_status | jobId | What one album's scan is doing right now, for the worker screen on entry or re-entry: `state` (running, queued, done, done_errors, stopped, error), `paused`, `progress` (the live scan snapshot while it runs, else null), `queue_position` (1-based place in line, else null), `errors` and `error_samples` for frames it could not read, and `resume_stage` (where a resume would continue: scan, group, pick, identify, taste or done). A stored `scanning` album the engine no longer runs reads as `stopped`, and an album that was only indexed does too |
| jobs | none | Albums with total/done frame counts and hidden `copies`, folder-name fallback for unnamed albums. `identify_off` lists the naming steps an album does without and `identify_why` says why, by step: `lanes` (this shoot type has no use for it), `album` or `settings` (switched off there), `no_service` (no model to ask) |
| review | jobId | frames and detections. `newestAfterId` (omitted when 0) is the album's newest-session edge: frames with a larger id arrived in the most recent import that added frames |
| scan | root?, jobId?, label?, profile?, recursive=true, stage="cull", readPlates?, readNumbers?, includePeople?, overrides?, scanProfile?, blurStrictness?, burstGap?, groupingSensitivity?, groupingPause?, groupingKeepPans?, groupingMerge?, groupingFocusAnchor?, groupingStacks?, workflowMode?, identifyScope?, leaveOut?, readOnly? | New/resumed jobId; stage index, cull, all, or identify (existing job required). `readOnly` makes this run write nothing into the source files, whatever the album's stored auto-apply says; it is run-local and never stored. An import that adds frames to an existing album also moves its newest-session edge (`newest_session_after_id`, read back through `review`) to the highest id the album held before; a scan that adds nothing leaves it. The sheet's choices are stored on the new album only; a grouping word is normalised to off/gentle/normal/eager and a pause to 0–10. `scanProfile` is the shoot type; `overrides` is a map of detector/reader switches (`profile::Feature` keys to booleans) and a missing key follows the type; `readPlates` / `readNumbers` / `includePeople` are the older single switches. `workflowMode` ("both", "cull" or "identify") is normalised and stored on the new album; "cull" runs no identification lane, "identify" clears the scan's automatic cull. `identifyScope` ("keepers" or "everything") is normalised and stored on the new album; the automatic identification at the end of a scan then works on that scope. `leaveOut` lists photos of the folder that stay out, named as `folder_photos` names them |
| pause / resume_scan | jobId? | Hold the running scan, or let it go on; with the jobId of an album that is read by itself, that reading. Returns status |
| stop | none | Stop the running scan; return status |
| unqueue | jobId | Take a waiting album out of the line; its status goes back to `stopped` and it can be started by hand |
| identify | jobId, scope?, onlyNew=false | operation; readers, grouping consensus and registry seeding. `scope` ("keepers" or "everything") overrides the album's `identify_scope` for this run; omitted, the album's setting applies (default "keepers"). "keepers" identifies the effective keeper: a frame picked by hand (which suppresses the suggestion for its burst), or, with no hand pick in the burst, the engine's suggested pick (`d.burst_pick=1 OR i.burst_pick=1`); "everything" identifies every unreviewed non-bystander subject, culled or not. `onlyNew` is the incremental run the review screen offers after a redetect or re-import: subjects already read are left alone; false reads every unaccepted subject again |
| identified | jobId | The album's identified subjects, for the review list: `rows` (unreviewed first, then those with a number or plate), `total` and `unreviewed`. A subject counts when it has a number, plate or attributes; hidden copies are left out |
| skip_identify | jobId | Accept the album's identifications as they stand: every unread vehicle/person subject is marked read without a model call, so Review opens. New subjects found later still count as unread. Returns `{ok, skipped}` |
| write | jobId, dryRun=false, embedInRaw=false | operation; put what is decided about each photo into its file, as far as the settings have it written: stars, colour label, keywords, caption and Greycard's flag. A RAW file gets an `.xmp` beside it, a JPEG carries it inside. What another program set since stays unless the `overwrite_*` settings say otherwise, and a file that says it already is not opened. The task ends with the detail `{n} of {total} files written`. With `lightroom_bridge` on, a package for the plug-in follows. A dry run logs the keywords and changes nothing |
| write_preview | jobId, compare=true | What `write` would put into each file, changing none: `photos` in the album's order (`id`, `name` inside its folder, `thumb`, `verdict` keeper, rejected or undecided, `stars`, `label`, `keywords`, `caption`, `change`: whether its file changes, `keeps`: what another program set there that stays, of `rating`, `label`, `caption`, `flag`), `changed` (how many files change), `beside` (how many get an `.xmp`), and whether `stars`, `label` and `caption` are written at all. `compare: false` opens no file: it answers at once, with `change` and `changed` null |
| lightroom_export | jobId | Write the album's verdicts to `%USERPROFILE%\.conrod\bridge\out\<album>-<unix>.json` for the Conrod Bridge plug-in: one entry per visible, non-copy, done frame with what `write` puts into its file: `rating` (0–5 stars), `pick` (1 keeper, -1 rejected, else 0) and `label` (the colour the settings give it, else null), and keywords (`<prefix> keeper`, `<prefix> cull`, `<prefix> burst <n>`), plus `stars`/`burst`/`keeper`. `collection` names the collection the plug-in creates. Returns `package` (name without `.json`), `photos` and the absolute `path`. The package is written `*.json.tmp` then renamed, so the plug-in never sees a partial file |
| lightroom_pending | dir="in" | `{packages: [{name, album, photos, age_s}]}` for the `*.json` packages in `in` or `out`, newest first. `*.tmp` is ignored. Reading never consumes a package |
| lightroom_import | jobId, catalog? | Apply what the photographer decided in Lightroom. Without `catalog`, consume every package in `bridge\in` (a package for the other direction, an unknown format or a newer version goes to `failed\` with a `.txt` reason; a bad photo entry is skipped and counted) and move it to `done\`. With `catalog`, read a Lightroom Classic `.lrcat` read-only/immutable and apply its flags instead. Matching is by normalised absolute path, then file name plus capture time within 2 s, only when exactly one album frame qualifies. Writes `images.catalog_rating`, `catalog_pick`, `catalog_label`, `catalog_at` and nothing else, only when a value changes. Returns `matched`, `unmatched` (package/catalog entries with no unique frame), `missing` (album frames with no catalog entry), `percent` (share of effective keepers carrying `pick=1`, 0–100 or null), `skipped`, `failed` and `left` (packages that matched nothing in this album, so they stay in `in\` for the album they belong to) |
| lightroom_plugin_status | none | Where the Conrod Bridge plug-in stands: `installed`, `version`, `bundled`, `bundledVersion`, `needsUpdate`, `modules` folder, `path`, `running` (is Lightroom Classic open), `enabled` (the bridge setting) |
| install_lightroom_plugin | none | Copy the bundled Conrod Bridge plug-in into Lightroom's Modules folder, replacing only our own folder and marker; a same-version build is left alone. Returns `installed`, `updated`, `version`, `path`, `running`. Restart Lightroom Classic after an install or update |
| remove_lightroom_plugin | none | Remove only our plug-in folder from Lightroom's Modules folder. Returns `{installed: false, removed, path}`; a second remove is a no-op |
| programs | none | The photo programs on this computer: `lightroom` (`found`: Lightroom Classic is installed here; `asked`: the setting `use_lightroom`, for one on another computer; `plugin`: this system has a folder for the plug-in) and `greycard` (`cli_found`, `cli_version`: its command, which keeps its library up to date; `ui_found`: its window) |
| open_in_greycard | path | Open a photo or a folder in Greycard, in its window if one is up |
| greycard_presets | jobId? | The presets in the user's Greycard store (`greycard presets`, no `--dir`): `store`, and `presets` as `name` (exact, from each `.gcp`), `path`, `sections`, `remembered`, `available`. With a `jobId`, the preset the album remembers is marked on its entry (`remembered` on the entry and as `{name, path}`, or null) — added as an unavailable entry when the store no longer lists it — plus `pickedCount` and `keeperCount` (0 with no album). An album remembers via the `greycard_preset` / `greycard_preset_path` settings fields (or `remember` below) |
| greycard_apply_preset | jobId, preset, scope?, imageIds?, imageId?, includeEdited=false, remember=false | operation; lay one Greycard preset (exact `name` or `.gcp` `path`) over a scope of the album, one history step (`Preset: <name>`) per file, so it can be undone in Greycard. Explicit only — never run by an import or scan, and refused while this album is scanning. `scope`: "keepers" (default; every effective keeper — a hand pick, or the suggested pick when its burst has none), "picked" (hand picks), "selected" (exactly `imageIds`) or "single" (one `imageId`); no scope follows `imageId`/`imageIds` when given. Files already carrying a Greycard edit (the CLI reports 2+ states) are skipped unless `includeEdited`. Applied in bounded chunks; a file the CLI stops on (corrupt/newer sidecar) fails alone, the rest still run. The task's `detail` ends with the exact counts (`x applied, y unchanged, z skipped (already edited), w failed of n files`); any failure fails the task with the first failed file named (every failure is also a log line), and an unknown preset, an empty scope or a missing CLI fails it before any file is touched. `remember` stores the preset on the album. No Lightroom develop preset is applied: the Conrod Bridge plug-in intentionally never touches develop settings |
| copy_picks | jobId, destination, ids | Copy the original files of these frames of the album to `destination`, keeping each file's place from the album root down, in the background: one copy at a time per album, progress in files and bytes on the task, cancelled with `cancel_operation` on its key. Returns `{operation, task, destination, total, neededBytes}`. Each file copies to a temporary name in its destination folder, takes the source's modified time, is flushed and size-checked, then linked or renamed into its final name without ever overwriting (a taken name gains `_1`, `_2`, ...); stale temporaries of ours (untouched for an hour, in only the folders this copy writes to) are removed at the next copy, so a cancelled, failed or crashed copy never leaves a file that looks finished. Before copying anything, the task compares each file with every name along its suffixed chain (size first, then bytes, with progress and Cancel): identical content anywhere along the chain counts as already there and is not copied again, so pressing copy twice adds nothing. Free space is refused quickly by sizes alone before the task starts and exactly, in the same plain words, after comparing. The task detail ends with the counts in plain sentences (`74 photos copied. 5 were already there. 1 could not be copied: ...`), at most three failure reasons in it and the full list in the activity log; any failure fails the task. A destination gone or full stops the copy at once and says how many were not copied. Sources are only read (no sidecar is copied or changed); one missing source does not stop the rest |
| openrouter_check | key | Validate an OpenRouter key without spending a model call. Returns `{ok: true, label, limit, usage}` or `{ok: false, error}`; a blank key says to add one first. Alias: `open_router_check` |
| openCodeCheck | key | Validate an OpenCode key against its model list without spending a model call, and say whether JEV is listed. Returns `{ok: true, ...}` or `{ok: false, error}`. Aliases: `opencode_check`, `open_code_check` |
| provider_models | provider, host?, apiKey?, model? | Ask a provider which models its key can call. Returns `{models: [...]}`, or `{models: [], error}`. `model` is the model already chosen on the card, for services that verify it |
| decision_models | provider, host?, apiKey?, model? | The moment lane's model list: only photo-capable models the service itself offers. Returns `{models: [{id, name, image, unverified}], freeText, note}`, or `{models: [], freeText: true, error}` when the list cannot be read (OpenRouter keeps free text) |
| ollama_models | host? | Ask Ollama's `/api/tags` which models it has, with vision flags. `host` defaults to the saved vision host. Returns `{ok, host, online, models}`; on failure `ok` and `online` are false, with `error` and an empty list. Three-second timeout; a remote plain-http host is refused |
| decider_status | none | The decision model card: install state, download progress, VRAM, precision/quantization, and what the model will do for this machine |
| install_decider | none | Download the missing decision-model files in the background (resumable, hash-checked, disk-space checked), reporting task progress |
| models_status | none | Live local-model rows re-read from disk (`rows`, each with `id`, `downloaded`, `available`) plus the install in flight (`install`: real `done`/`total` bytes, or its plain `error`). The AI card polls this; cloud service rows are never in it |
| cancel_operation | key | Signal background cancellation |
| install_models | ids? | Install missing pinned model/tool assets in the background (resumable, hash-checked, disk-space checked). Empty/absent `ids` = everything missing (the Setup card); named manifest ids install exactly those assets and nothing else |
| save_settings | settings fields | Updated settings |
| delete_job | jobId | Remove album records; original photographs stay intact |
| mark | imageId, stars?, rejected?, picked? | stars 0–5, null restores automatic; omitted fields unchanged |
| edit_detection | detectionId, fields below | Updated attributes; preserves unsent fields |
| bulk_edit | ids, number?, rejected?, bystander?, reviewed? | Apply to selected detection IDs |
| preview | imageId | Cached, oriented preview path |
| filling | jobId | Start missing-thumbnail extraction; also used when opening indexed albums |
| rescore | jobId | operation; apply learned/current scoring to stored features, preserving hand ratings |
| rescan | jobId | operation; re-read every photo and re-measure sharpness inside the stored boxes, preserving all hand edits |
| pick_keepers | jobId | Best subject per car per pass |
| focus_points | jobId | operation; read the camera's autofocus area from each Canon RAW (CR3, CR2) file, rate frames with no subject inside it, then regroup |
| redetect | jobId | operation; run the detector at a one-off 0.25 confidence and 2% box over the frames with no subject, then regroup |
| composition | jobId | operation; measure placement, balance, symmetry, background clutter and leading lines for every frame |
| collapse_copies | jobId | operation; hide the extra imports of one shot (same time, size and sampled bytes) as `copy_of`; bursts, picks, counts and writes ignore them |
| restore_copies | jobId | operation; show every hidden copy again, then regroup |
| taste_rank | jobId, force? | operation; score each frame's cached preview with the learned taste head into `images.taste` (skips scored frames unless `force`); `head: false` when no head is installed |
| group / regroup | jobId | operation; embeddings, groups and consensus |
| rerun_stage | jobId, stage, full=false, scope? | operation; run one pipeline stage again on a finished album without redoing the whole thing. `stage` is `detect`, `rate`, `identify`, `moments` or `pick`. detect re-finds boxes through the detector and merges them into the stored rows, so a reviewed, read, starred, rejected or named subject keeps its markings (an unmarked box the detector no longer finds is dropped); rate is `rescore` (re-measure pixels, re-derive, re-pick; a hand star is never lowered); identify is the incremental identify run (`full` reads every unaccepted subject again, `scope` overrides the album's for this run); moments re-judges every keeper frame, judged or not, then re-picks; pick recomputes burst keepers (a hand pick always wins). One rerun at a time across the library, and never beside a scan, a queued album or any other operation on the album. No stage runs another |
| stage_pause | jobId, stage, paused=true | Pause one wire stage (`identify:ocr`, `identify:decision`, `identify:vision`, `group`, `pick`, or a cull stage) at its next unit boundary, or resume it with paused=false. A model call in flight always finishes. A paused cull stage holds the scan lanes, as `pause` does. Persisted on the album as `native_stage_pause` |
| stage_skip | jobId, stage, skip=true | Mark one stage skipped (skip=false clears it without running the stage) and return its one-line `consequence`. The run continues to the next stage. `read`, `detect` and `sharpness` cannot be skipped. Persisted as `native_stage_skip` |
| stage_rerun | jobId, stage, full=false | Run one stage again by its wire id: `detect`, `sharpness`, `identify:ocr`/`identify:decision`/`identify:vision`, `group` or `pick`. Clears that stage's skip first, then uses the rerun_stage guards: no scan or queued scan, one rerun at a time, incremental identify (read subjects skipped), judged bursts skipped, hand picks and reviewed work untouched |
| accept_type_suggestion | jobId, type | Accept the Decision stage's type suggestion for an `auto` album. Stores it on the job and resolves the vision prompts from that type for the reads still to come; already-read subjects, judged bursts and hand-set readings are untouched. An unknown type is refused, and an album whose vision stage already finished is a plain no-op (`accepted: false`) |
| rename_job | jobId, label? | Trim label; blank/null restores folder name |
| update_job_settings | jobId, patch | Merge `patch` (an object of snake_case album settings; see Grouping settings below) into the album's own settings. `use_vlm` takes a boolean, or null to follow the global switch again. A change to `burst_gap`, `scan_profile` or `overrides` regroups the album in place, and so does a grouping key when no scan is running. A new `scan_profile` also takes the photographer's defaults for that type. A stored type is kept as it is; a *new* type this build does not offer falls back to Motorsport (the capability registry, `capabilities.rs`). Returns `{ok, jobId, settings, regroup}` |
| set_include_people | jobId, value | Turn people on or off for one album. Turning them on for an album whose scan skipped faces finds faces and eyes in the background (`operation`); turning them off only saves the flag. Returns the `update_job_settings` result plus `operation` |
| set_feature | jobId, feature, value? | Switch one detector or reader on or off for an album (`feature` is a `profile::Feature` key; an unknown key is refused); `value` null or omitted goes back to the shoot type's default. Turning faces on starts a background `operation`; otherwise frames are re-rated and re-picked at once. Returns the `update_job_settings` result plus `operation`, `needsRescan` (true when vehicles, people or animals were switched on, which the detector never looked for) and `lanes` (the resolved summary) |
| preset_policy | preset, overrides?, includePeople?, userDefaults? | What Conrod will do for a shoot type, as the type picker shows it: the resolved detector and reader lanes after the given `overrides` (feature key to boolean) and `includePeople`. `userDefaults` is an album's own copy of the photographer's defaults; without it, the saved profile in the global settings applies. The summary also carries `enabled`: whether this build offers the type (the capability registry, re-enablable with `Settings.preset_overrides`) |
| summary | jobId | job, counts, images, numbers (with entry-list descriptions), plates, map_size, by_region |
| shoot_stats | jobId | The shoot's statistics card: frames/copies, size, cameras, lenses, most-used camera/lens/aperture/shutter/ISO/focal length, per-value histograms, pans, bursts, blur verdicts, AF summary, keepers, rejects, stars, capture range and `shooting_seconds` (from first photo to last without breaks of 4 hours and longer). `catalog_match` compares the keepers an import has found in Lightroom. Backfills an old album's lens/ISO/file size first (`backfilled`: rows read) |
| global_stats | none | The same numbers for the whole library: albums/complete albums, frames/complete frames, copies hidden, size, effective keepers, rejected photos (by hand or by the engine, as Review shows them), pans, bursts, blur verdicts, AF summary, shooting time (sum, average and longest of the albums' `shooting_seconds`, and how many albums have one). Gear and exposure lists (`cameras`, `lenses`, `most_used`, `f_numbers`, `shutters`, `isos`, `focal_lengths`) count **only complete albums** -- those whose every visible frame has a non-empty camera and lens and a non-null ISO, f-number, shutter and focal length. `af.soft` uses the app's global `settings.blurred_below` (per-album strictness is not stored per frame). Nothing is backfilled from the files |
| cover | jobId, full? | {path, source} or null; existing crop or best thumbnail, swapped for the cached loupe view when full=true and one exists |
| known | none | Known-vehicle records |
| save_known | plate, old_plate?, make?, model?, colour?, team?, race_number?, driver?, country?, body_type?, sponsors?, embedding?, aliases? | Save a vehicle. `old_plate` is the entry this one replaces, renamed or merged: it is deleted, and its body type, sponsors and look come along where this one has none. The last four stay as they are when left out |
| delete_known | plate | Delete registry entry. Returns it as `known` lists it, for `save_known` to take back, or null |
| delete_all_known | none | Delete every registry entry. Returns `{removed}` |
| export_known | none | CSV text |
| import_known | csv | written, skipped; supplied nonblank fields win |
| seed_known | jobId? | looked_at, cars, written, known; grouped consensus fills blanks and preserves aliases |
| folder_photos | root; recursive (default true) | What an import of the folder would find: `root`, `photos`, `fresh` (not in the library yet), `album`, the name of the album it already is, or null, and `folders`, one per folder with photos of its own: `path` from the root down (`/` between, empty for the root) and `photos` (`name`, `known`). Starts nothing |
| import_places | none | `places`: folders with photos beside the library's albums that are none themselves (`path`, `name`, and `within`, the path of the folder they are in), the newest album's first. Starts nothing |
| import_entries | csv | path, count; validated CSV is saved under entries/ and selected for subsequent scans |
| cache_info | none | path and file/byte totals for thumbs, previews, crops, orphaned, total |
| cache_clear | orphaned=false, previews=false, jobId? | Clear only selected native cache files |
| reset_identifications | jobId? | Remove identification results; preserve detections/manual work |
| reset_ratings | jobId? | Clear hand stars and reject flags on frames and detections, back to the measured baseline; one album, or all when `jobId` is left out. Refused while work is running. Re-picks the album's keepers. Returns `{ok, frames_cleared, detections_cleared}` |
| reset_detections | jobId? | Remove detections/crops, return images to pending; keep photographs |
| reset_album | jobId (required) | Return one album to just after import, in one transaction: delete every detection and clear every measurement, star, pick, reject and identification on its frames, delete its cached crops and thumbnails, and leave the album ready for a first scan ("indexed", 0 done). Keeps its settings, the global registry and training labels, and every photograph and XMP sidecar. Frames keep only id, album and path |
| reset_all | none | Empty albums and native caches; keep registry, training, settings and originals |
| worker_limits | none | Worker pools `cull`, `detect`, `preview` and `identify`, each `{current, min, max, default, live}`, plus `cores` and a `note`. `live` is always false: a change applies from the next scan, never to a running pool |
| bench_pick | count?, without? | Frames for the model bench: `[{imageId, path, thumb, sharp}]`, at most `count` (10) sharp ones from the library but the images in `without`, `thumb` a picture of the biggest car on each, which is what `bench_run` shows the models |
| bench_run | items, models | Run each model over the items and score its answers against the typed truth. `items`: `[{path, sharp, truth?: {make?, model?, colour?, number?}}]`; a blank truth field is not scored. `models`: `[{service_id, model}]` (`service_id` names a vision server in Settings). Only frames in the library are read. Returns one row per model, best first: `{serviceId, provider, model, score, sharpScore, blurryScore, avgSecs, errors, answers}`. Writes nothing |
| describe_image | path | Run one library frame through the saved vision model and return `{make, model, colour, number}`; the answer is not stored. A path outside the library is refused |
| watch_status | none | active, folder, jobId, recursive, interval, added, checked, message |
| set_watch | active, jobId?, path?, recursive?, interval? | Persistent watch; newly settled files resume the album's selected processing stage |

## Removed commands

`training_status`, `train_label`, `undo_label`, `train_model`, `forget_model` and
`train_taste` were removed with the Train tab (be1df63) and are no longer
accepted: they now fail to parse like any unknown action. The `sharpness_labels`,
`native_labels` and `native_label_undo` tables and the `detections.predicted_stars`
column are kept, along with any labels a person saved in them; nothing trains
from them or writes them any more.

## Detection edits

Text fields: make, model, colour, team, driver, country, personName, raceNumber, plate, plateState, bodyType.
`number` and `race_number` alias raceNumber; plate_state and body_type aliases support
existing UI records. `sponsors` is an array of strings. Null clears a field; omission
leaves it alone. rejected/bystander are booleans; reviewed defaults to true.
Edit stars 1–5 sets a hand rating; 0/null restores automatic rating. `mark` deliberately
allows manual zero. Numbers retain digits, plates are normalized, sponsor lists are deduplicated.

## Grouping settings

`update_job_settings` (`jobId`, `patch`) and `save_settings` take these album
fields, in snake_case like every settings key. Each defaults to the behaviour an
album had before it existed, so an older `settings_json` keeps grouping exactly
as it did. A change to any of them regroups the album in place, like a burst gap
-- `workflow_mode` and `identify_scope` are the exceptions: they change what the
next scan or identify run does and never regroup on their own.

| Key | Default | Meaning |
|---|---|---|
| burst_gap | 1.5 | Seconds between two frames of one camera that still belong to one burst |
| grouping_sensitivity | "normal" | How eagerly a time burst is split into moments: "off" is one stack per burst, "gentle" moves every cut threshold 1.5x looser, "normal" is the measured default, "eager" moves them 0.7x tighter (about 1/1.4). An unknown word reads as "normal" |
| grouping_pause | 0.8 | Seconds between two frames that count as a pause: the next frame starts a new moment if the picture also changed. Clamped to 0..10 when used; 0 disables the pause cut |
| grouping_keep_pans | true | `false` compares a panning frame's box like any other, instead of allowing it to travel further |
| grouping_merge | true | `false` keeps the time gap final; `true` joins neighbouring time bursts of one camera that look like the same subject a few seconds apart (same orientation, whole-frame look within 0.12, continuing subject boxes and vehicles' liveries within 0.50, chained no further than 30 s) |
| grouping_focus_anchor | true | `false` leaves a frame the detector missed with no subject, rather than anchoring it on the camera's focus area (`af_*`) |
| grouping_stacks | true | `false` gives every frame a stack of its own (dense keys, in moment order, and stable across regroups) and suggests no keeper: a "best of stack" pick would mark every frame, which says nothing |
| workflow_mode | "both" | What this album's scans do: "both" is scan, cull and identify; "cull" is scan and cull with no identification lane; "identify" clears the automatic cull after a scan. Trimmed and lowercased when read; an unknown or missing word is "both" |
| identify_scope | "keepers" | Which subjects this album's identify lane works on: "keepers" is the effective keeper the UI shows -- the frame the photographer picked by hand when its burst has one (which suppresses the suggestion), otherwise the engine's suggested pick (`d.burst_pick=1 OR i.burst_pick=1`); a hand star alone is not a keeper. "everything" is every unreviewed non-bystander subject, culled or not. Independent of `workflow_mode`, which decides whether the lane runs at all. Trimmed and lowercased when read; an unknown or missing word is "keepers" |

## Events and previews

The engine emits `status` when the TaskHub revision changes. The window refreshes albums and
review on changes, throttles scan refreshes to four seconds and has a five-second fallback.
Preview/crop paths are ordinary filesystem paths the window reads directly. A native folder picker
replaces the Python web folder-browsing routes. Index-only albums extract thumbnails when
opened without running detection. Full previews are generated when viewed.

The window reads the snapshot of the running scan four times a second, and once more after it ends.
An album whose subjects are read outside a scan (`identify`, or a rerun of a naming step) has a
snapshot of the same shape, one for each such album: `reading` is true, the steps it has no part in
are `skipped`, and `state` is `starting` while the photos of another album are measured first.

## Isolation and releases

Set CONROD_HOME to an isolated directory for tests. Never exercise writing on originals.
Watch uses the saved native scan stage; older albums default to cull. Index-only watches
stay index-only. Disabling watch removes its saved configuration.

App updates are not engine commands. The window's updater (`crates/conrod-ui/src/update/`) reads a
signed `latest.json` (stable channel) or `beta.json` (beta channel) from the `updater` GitHub release
and installs the signed installer in place. See RELEASING.md.
