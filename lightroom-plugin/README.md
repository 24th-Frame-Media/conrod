# Conrod Bridge - Lightroom Classic plug-in

A two-way, file-based bridge between Lightroom Classic and the conrod
photo-culling app. Neither app has to be running while the other works:
packages are written atomically and picked up later, so a 3,000-frame import
cannot time out.

The plug-in lives in `ConrodBridge.lrplugin/`. It is plain Lua (Lightroom
Classic's Lua 5.1): no network, no credentials, no signing, no external
modules.

## Install

Conrod installs the plug-in for you: **Settings → Lightroom → Install plug-in**
copies this folder into `%APPDATA%\Adobe\Lightroom\Modules\` (macOS:
`~/Library/Application Support/Adobe/Lightroom/Modules/`) and keeps it current
when the app updates. Restart Lightroom Classic after an install or update.

By hand:

1. In Lightroom Classic: **File > Plug-in Manager > Add**, then choose
   `lightroom-plugin/ConrodBridge.lrplugin`.
2. Or copy the `ConrodBridge.lrplugin` folder into
   `%APPDATA%\Adobe\Lightroom\Modules\` and restart Lightroom Classic.
3. The three commands appear under **Library > Plug-in Extras**.

Requires Lightroom Classic 6 or later. `Info.lua` targets `LrSdkVersion = 6.0`
and `LrSdkMinimumVersion = 6.0`, so the same bundle runs on current releases
without claiming newer APIs.

## Folders

All under `<home>\.conrod\bridge`, where `<home>` is what
`LrPathUtils.getStandardFilePath('home')` returns (the user's profile folder).
Lightroom has no `os.getenv`, so nothing else is tried: when Lightroom does not
say where home is, the plug-in says so and does nothing. The plug-in creates
`in\` and `out\` when needed.

| folder | written by | read by | purpose |
|---|---|---|---|
| `in\` | this plug-in | conrod | the photographer's ratings, flags and labels |
| `out\` | conrod | this plug-in | verdict packages and preset packages to apply to the catalog |
| `done\` | either | nothing | consumed packages, renamed `<name>.<unix>.done` |
| `failed\` | either | nothing | packages that could not be read or validated |

Only `*.json` is read; `*.tmp` is ignored, so a partial write is never
mistaken for a package. After a successful import the package is moved to
`done\`. A package that fails validation is moved to `failed\` with a message.

## What each menu item does

### Send flags to Conrod

Reads the current selection (`catalog:getTargetPhotos()`; with nothing selected
Lightroom returns the whole filmstrip/folder), reads `path`, `rating`,
`pickStatus`, `colorNameForLabel` (plus `fileName` and `dateTimeOriginal`),
and writes `in\<album>-<unix>.json` with `direction: "to-conrod"`.

- Every photo entry carries `path`, `rating`, `pick`, `label`; unknown values
  are JSON `null`, never invented. `colorNameForLabel` values `none`/`grey`
  become `null`.
- One entry per file: if a master and a virtual copy of it are both selected,
  the master's flags are sent, so conrod's path matching is never ambiguous.
- Entries are sorted by normalised path, so package diffs stay readable.
- Written as `<name>.json.tmp` and renamed into place.
- Shows `Wrote N flags (M picked, K rejected, R rated)` and the file path.
- Writes nothing to the catalog and touches no develop settings.

### Apply verdicts and presets from Conrod

Lists `out\*.json` newest first (album label, photo count, age) and lets you
choose one; the newest is preselected. Preset packages say so in the list and
name the preset. **Check only** validates and reports without changing
anything.

On **Apply** the plug-in:

1. Validates `format`, `direction: "to-lightroom"` and the package kind.
   Version 1 is a verdict package; version 2 with `kind: "preset"` is a preset
   package (see below). An unknown kind, a mismatched version and kind, or a
   higher version is moved to `failed\` with the reason, never half-applied.
2. Matches by absolute path (lower-case, `/` and `\` normalised). Only master
   photos are matched; virtual copies share their master's path and are
   skipped so the verdict lands on the photo you see.
3. Shows a preflight: **matched / not in this catalog / skipped (no verdict)**.
4. Applies in chunks of 50 inside
   `catalog:withWriteAccessDo("Conrod verdicts", …, { timeout = 60 })`, with a
   progress dialog and Cancel between chunks.
   - `rating` only when the entry carries one.
   - `pickStatus` (-1/0/1) only when the entry carries one.
   - `colorNameForLabel` only when the entry carries one.
   - `keywords` are added (`photo:addKeyword`), never removed.
   - `collection`, when present: found or created inside a collection set named
     `Conrod`, and the **picked** photos of the chunk are added to it.
5. On success moves the package to `done\<name>.<unix>.done`.
   On failure or Cancel it stays in `out\` and the dialog reports exactly what
   was applied. Re-running is safe: setting the same values again and
   re-adding keywords/photos is idempotent.

Every value is checked before a write block starts. Lightroom reports a value
it refuses only when the block ends, names no photo, and undoes the whole
block, so a block that still ends that way is tried again one photo at a time:
the photos Lightroom accepts are applied, the one it refuses is counted as
failed. "No stars" is written as nil (0 is refused) and only on a photo that
has stars when replacing is allowed. A colour is never cleared. Protected calls
use `LrTasks.pcall`, because a plain `pcall` inside a write block breaks
creating keywords and collections. A rating or colour label is written only when the photo has none
unless the package's `overwrite` object allows replacing it; a pick flag is set
only on an unflagged photo and is never cleared.

#### Preset packages

A preset package (version 2, `kind: "preset"`) names one preset Lightroom
already has and the photos to give it to. It never changes ratings, picks,
labels, keywords or collections, and a verdict package never applies a preset.

On **Apply** the plug-in:

1. Finds the preset by exact name and group through
   `LrApplication.developPresetFolders()`, where the group is the folder name.
   A preset with no group is listed by Lightroom in the folder
   "User Presets", so a null group means that folder. The package's `uuid` is
   ignored: Lightroom's `preset:getUuid()` is not the id inside the preset
   file. With no match, or more than one, nothing is changed and the package
   stays in `out\`. The message says to restart Lightroom Classic or import
   the preset file, and shows `preset.file`. If a preset folder cannot be
   read, the message says Lightroom's presets could not be read and nothing is
   changed. Settings are never built from the file; only the preset object
   Lightroom returns is applied.
2. Skips every listed photo that already has adjustments, unless
   `include_edited` is exactly `true`. Edited photos are found with a catalog
   search on `hasAdjustments`. If that search fails or errors, the plug-in
   stops, changes nothing and leaves the package in `out\`: it never assumes
   a photo is unedited.
3. Shows a preflight with exact counts: will get the preset, skipped because
   edited, not in this catalog, and videos or invalid entries. **Check only**
   shows the same counts and changes nothing.
4. Applies the preset with `photo:applyDevelopPreset(preset, nil)`, keeping
   Lightroom's defaults, in chunks of 50 inside
   `catalog:withWriteAccessDo("Apply Conrod preset: <name>", ...)`, so Edit >
   Undo names the step. Only master photos are matched; videos and invalid
   entries are counted and skipped.
5. Moves the package to `done\` only when every photo that should get the
   preset got it. The dialog reports exact applied and failed counts: a chunk
   that fails and is rolled back counts none of its photos as applied, and a
   chunk Lightroom leaves queued or aborted because it was busy counts as not
   applied, stops the run, and says Lightroom was busy. On a
   partial failure or Cancel the package stays in `out\`. Running it again
   then skips the photos already done, because they now have adjustments, and
   tries the rest again. That is not true when edited photos are included:
   with `include_edited` exactly `true`, running it again applies the preset
   again to every photo it can reach, including the photos already done,
   which overwrites later edits to the preset's settings.

### Show pending packages

Lists `out\` newest first with album label, photo count and age. Preset
packages are named as presets in the list. Then reveals the folder in Explorer.

## Package format

```json
{
  "format": "conrod.lightroom.bridge",
  "version": 1,
  "direction": "to-conrod",
  "album": { "label": "Race Week", "root": "D:\\…\\01_RAW" },
  "created_at": "2026-11-19T16:00:00Z",
  "producer": { "app": "conrod-bridge", "version": "1.0.0" },
  "photos": [
    { "path": "D:\\…\\20261006_0202.CR3",
      "rating": 5, "pick": 1, "label": "green" }
  ]
}
```

Verdict packages (`version: 1`, `direction: "to-lightroom"`) may also carry
`collection`, per-photo `keywords`, and conrod's own `stars`, `verdict`,
`burst` and `keeper` fields. The plug-in ignores
`stars`/`verdict`/`burst`/`keeper`; the rest are applied as described above.

Preset packages are version 2 with `kind: "preset"`. Their photos carry the
path only, and they carry a `preset` block and `include_edited`:

```json
{
  "format": "conrod.lightroom.bridge",
  "version": 2,
  "kind": "preset",
  "direction": "to-lightroom",
  "album": { "label": "Race Week" },
  "created_at": "2026-11-19T16:00:00Z",
  "producer": { "app": "conrod", "version": "1.0.0" },
  "preset": { "name": "Track Warm", "group": "Racing",
    "uuid": "0123...", "file": "D:\\...\\Track Warm.xmp" },
  "include_edited": false,
  "photos": [ { "path": "D:\\...\\20261006_0202.CR3" } ]
}
```

`group` may be null; `uuid` is ignored. Unknown fields are ignored. The full definition
is `docs/plans/lightroom-bridge.md` in the conrod repository.

## Self-test

`Json.lua` (encoder/decoder) is covered by `Selftest.lua`:

```sh
nix shell nixpkgs#lua5_1 -c lua scripts/run-json-selftest.lua
```

It prints one line per test and exits non-zero on failure. `Selftest.lua`
itself prints nothing and never exits, because it loads inside Lightroom.

The plug-in logic itself is covered by `scripts/test-lightroom-plugin.lua`,
which runs the real plug-in files under plain Lua 5.1 with stubbed Lightroom
modules:

```sh
nix shell nixpkgs#lua5_1 -c lua scripts/test-lightroom-plugin.lua
```

To run the JSON tests inside Lightroom, temporarily add this to
`LrLibraryMenuItems` in `Info.lua`, reload the plug-in in the Plug-in Manager,
and use the menu item:

```lua
{ title = 'Run self-test', file = 'MenuSelftest.lua' },
```

## Safety

- Never deletes, renames or moves a photo file.
- Develop settings change only for a version 2 preset package, only by applying
  a preset Lightroom already has, and only to the photos that package lists
  (skipping photos that already have adjustments unless the package includes
  them). A preset package never writes a rating, flag, label, keyword or
  collection, and no package writes a rating, flag or label it does not carry.
- Catalog write locks are held for 50 photos at a time, never for a whole
  package.
- Missing previews or offline photos are not fatal: they are counted, and only
  the photos present in the catalog are changed.
