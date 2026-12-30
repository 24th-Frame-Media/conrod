# Conrod - Lightroom Classic plug-in

Cull a folder in Conrod, then bring the stars, flags and colours back into
Lightroom. The plug-in adds one window inside Lightroom that says what to do
next, and the same steps as menu items.

## Install

On Windows, use the installer or unzip the whole portable folder (beta 4 or later).
In Conrod, **Settings > External > Install in Lightroom**
copies this folder into `%APPDATA%\Adobe\Lightroom\Modules\` (macOS:
`~/Library/Application Support/Adobe/Lightroom/Modules/`) and keeps it current
when the app updates. Restart Lightroom Classic after an install or update.

By hand: in Lightroom Classic choose **File > Plug-in Manager > Add**, then
`lightroom-plugin/ConrodBridge.lrplugin`. Requires Lightroom Classic 6 or later.

## Use it

Open the window with **Library > Plug-in Extras > Open the Conrod window**. It
stays open and follows the folder or collection you are looking at.

1. Press **Cull in Conrod**. Conrod opens with the folder filled in.
2. In Conrod, press **Start**.
3. Back in Lightroom, press **Get results**.

The window says in one sentence where you are and what comes next. A button is
dimmed when it cannot work, and its tooltip says why.

| Button | What it does |
|---|---|
| Cull in Conrod | Sends the folder (with or without subfolders), the collection, or only the selected photos to Conrod. The stars, flags and colours already in Lightroom go along. |
| Get results | Finds the newest results for the folder in view. If none is waiting but Conrod has finished, it asks Conrod for them and waits up to a minute (you can cancel). Shows what will change, then waits for **Apply**. |
| Apply a preset | Gives the photos Conrod listed a develop preset Lightroom already has. Shows what will happen first. |
| Show this photo in Conrod | Shows the selected photo in Conrod. |

The same four, plus **Send my stars and flags to Conrod**, are under
**Library > Plug-in Extras**.

### What Get results brings in

Ticks: Stars, Flags, Colours, Keywords, Collection. They are remembered.
**Replace what I set by hand** is off every time the window opens: with it off,
stars, flags and colours you set yourself stay as they are. "Rejected" is only a
flag in Lightroom; no photo is deleted. Nothing is written until you press
**Apply**, and each write block (up to 500 photos) is one step in Lightroom's history, so Ctrl+Z (Cmd+Z) once undoes one block. The message after a change says how many times to press it.

Nothing outside the folder in view is changed. Develop settings are never
touched, except by **Apply a preset**.

### Plug-in Manager

**File > Plug-in Manager > Conrod** says whether Conrod was found and whether
anything is waiting. Under **Troubleshooting** are **Choose Conrod...**, a
button that opens the shared folder, one that shows what is waiting, and a box
with the details to copy when you contact the Conrod team.

## For developers

Neither app has to be running while the other works: requests and results are
small files, written whole and then put in place, and picked up later.

### Layout

`ConrodBridge.lrplugin/`:

| file | job |
|---|---|
| `Info.lua` | manifest: SDK 6, six menu items, `PluginInfo.lua` |
| `Menu*.lua` | one per menu item: loads `Loader.lua` and runs an action |
| `Loader.lua` | loads the other files by name with `loadfile`, so a failure names the file and the cause; the modal message with a Details button |
| `Runner.lua` | runs an action in its own task, reports anything unexpected |
| `Window.lua` | the floating window; refreshes at most every 2 s, only reads |
| `Actions.lua` | what each button and menu item does |
| `Catalog.lua` | what is in view, the selection, batched reads (slices of 500, yielding) |
| `Packages.lua`, `Results.lua`, `Presets.lua` | read Conrod's files, plan, apply |
| `Write.lua` | write blocks and the retry rules below |
| `App.lua`, `Requests.lua`, `Paths.lua`, `Prefs.lua` | finding and starting Conrod, writing requests, files, LrPrefs |
| `Manager.lua`, `PluginInfo.lua` | the Plug-in Manager page |
| `Text.lua` | every sentence the plug-in shows |
| `Json.lua`, `Selftest.lua` | JSON, and its tests |

Menu scripts load again on every use, so nothing lives in module state;
choices are in `LrPrefs`. The plug-in works with `LrSdkMinimumVersion = 6`.
Newer calls (`presentFloatingDialog`, `showBezel`, `LrPrefs`, `LrTasks.sleep`,
`developPresetFolders`, `applyDevelopPreset`) are checked for before use.

### The shared folder

`<home>\.conrod\bridge`, where home is `LrPathUtils.getStandardFilePath('home')`
(Lightroom has no `os.getenv`; when it does not say, the plug-in says so and
does nothing).

| path | written by | purpose |
|---|---|---|
| `in\` | plug-in | requests to Conrod |
| `out\` | Conrod | results and presets |
| `done\`, `failed\` | plug-in | used files, renamed `<name>.<unix>.done` |
| `status\albums.json` | Conrod | state of each album; read only, never guessed; older than a day is reported as old |
| `app.json` | Conrod | where Conrod is, its version, `bridge_version` |

Requests (`direction: "to-conrod"`) are `import` (folder, collection or
selection, with marks), `open`, `results` and the version 1 flags file. They
need `bridge_version >= 2`, except the flags file. Conrod is started by running
the program named in `app.json` (or chosen in the Plug-in Manager) when it is an
existing file called `conrod`, `conrod.exe` or `Conrod.app`: on Windows as
`"start "" "<exe>""`, on macOS as `open '<path>'`. A path with `"` or `%` is
refused.

Results are version 1 files (`direction: "to-lightroom"`), presets are version 2
with `kind: "preset"`; a higher version is refused. Both are matched to the
folder in view by `album.root` (equal, above or below) or by their photo paths.

### What Lightroom does that shapes the code

- A value Lightroom refuses (rating 0, `label = nil`) is reported only when the
  write block ends, names no photo, and undoes the block, even inside `pcall`.
  So values are checked first, and a block that still ends that way is retried
  photo by photo.
- "No stars" is written as `nil`, never 0. A colour is never cleared by the
  plug-in. `'none'` and `''` would clear one; `'gray'`/`'grey'` set a custom
  label that reads back as `'white'`, which counts as a colour set by hand.
- A plain `pcall` inside a write block breaks creating keywords and
  collections; everything uses `LrTasks.pcall`.
- A write block that never ran (Lightroom busy) changes nothing and is never
  counted. Up to 500 photos go into one write block, which is one step of Edit > Undo. A block Lightroom refuses is split in halves until the refused photo is alone.
- `getTargetPhotos()` returns the whole filmstrip when nothing is selected, so
  the selection is counted only when `getTargetPhoto()` is not nil.
- Presets are found by exact name and group. With no group, the plug-in checks
  "User Presets" first. If no name matches there, it checks all folders.
  More than one match at either step stops the job.
  Lightroom's preset id is not the id inside the file and is never used.

### Tests

```sh
nix shell nixpkgs#lua5_1 -c lua scripts/test-lightroom-plugin.lua
nix shell nixpkgs#lua5_1 -c lua scripts/run-json-selftest.lua
```

`scripts/test-lightroom-plugin.lua` runs the real plug-in files under plain
Lua 5.1 against a stand-in for Lightroom that follows what real Lightroom does:
tasks are coroutines (a plain `pcall` around a yielding call fails), the missing
globals are removed while plug-in code runs, a refused value ends the whole
block, windows block their task, and time is fake. It also collects every text
the plug-in shows and fails when one outside Details or Troubleshooting uses a
banned word. Add `--texts <file>` to write all texts, by screen, for review.

To run the JSON tests inside Lightroom, temporarily add
`{ title = 'Run self-test', file = 'MenuSelftest.lua' }` to
`LrLibraryMenuItems` in `Info.lua`.

### Safety

- Never deletes, renames or moves a photo file.
- Nothing is written to the catalog without a button press and, for results and
  presets, a confirmed summary.
- Develop settings change only through **Apply a preset**, only by applying a
  preset Lightroom returns, only to the photos Conrod listed, and photos that
  already have edits are skipped unless Conrod says to include them. A preset
  file never writes stars, flags, colours, keywords or a collection.
- Write blocks hold the catalog for up to 500 photos at a time.
