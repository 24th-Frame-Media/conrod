# Windows gate: the Slint spike (Phase 0 §0C)

Everything here runs on the Windows laptop, in PowerShell 7, from a checkout of
the lane branch. The spike is a throwaway crate; the numbers it prints decide
whether the port goes ahead (grid / RAM) and what the rest of the port must fix
(chrome, drop, colour, HiDPI, loupe).

Report the numbers in the table at the end, with the machine's CPU and GPU named
in the first row.

## 0. Prerequisites

- Rust stable for `x86_64-pc-windows-msvc` (`rustup default stable-x86_64-pc-windows-msvc`).
- Visual Studio Build Tools with the "Desktop development with C++" workload.
- Git, and a real Conrod data root (`%USERPROFILE%\.conrod`) with at least one
  album (job 116, Bathurst Thursday, 9,349 frames with cached thumbs, is the
  reference). If there is none, use the `--dir` fallback in step 3.
- The build needs no Nix, no Node, no Tauri.

## 1. Code on the laptop

The snapshot is already at
`C:\Users\kapsikkum\OneDrive - kapsikkum\Desktop\slint-conrod`
(workspace 1.0.5, same vendor tree as `feat/slint-ui`). If the orchestrator says
it is stale, copy `target/windows-gate/conrod-slint-ui.zip` from the dev machine
and extract it over that folder (`Expand-Archive -Force`), keeping `target\`.

`feat/slint-ui` is pushed to GitHub as a backup, so the laptop can also fetch it:
`git fetch origin feat/slint-ui && git switch feat/slint-ui`. The zip snapshot is
only needed when GitHub is not reachable from the laptop.

## 2. Build (release; the gates are release numbers)

```powershell
# ort-sys 2.0.0-rc.13 copies DirectML.dll three ancestors above its OUT_DIR and
# panics on a cold cache when these are missing (same workaround as CI).
New-Item -ItemType Directory -Force target\release\build\examples | Out-Null
New-Item -ItemType Directory -Force target\release\build\deps | Out-Null

cargo build -p conrod-ui-spike --release
```

The binary is `target\release\conrod-ui-spike.exe`. It prints its metrics to the
console, so run it from PowerShell, not by double-clicking.

### 2b. The real app (the gates in §5-§7 run this one)

```powershell
New-Item -ItemType Directory -Force target\release\build\examples | Out-Null
New-Item -ItemType Directory -Force target\release\build\deps | Out-Null
cargo build -p conrod-ui --release
```

`target\release\Conrod.exe` is the Slint app. Measure its **startup time** (cold,
after a reboot or a fresh logon): from the double-click or `Measure-Command { .\target\release\Conrod.exe }`
until the window is drawn (splash first, then Library). Paste it in the table
(gate: note it; compare with the Tauri app's startup on the same album set).

## 3. The runs

Each run prints its metrics when the window closes; the `--fling` run closes
itself. Copy the whole console block for each into the report.

### 3a. Grid over the real album (job 116, Bathurst Thursday, 9,349 frames)

```powershell
.\target\release\conrod-ui-spike.exe --job 116 --fling
```

What it does: opens the real engine (`Desktop::open` on `%USERPROFILE%\.conrod`),
dispatches `review` for the album, prints `review: N frames in X ms`, then
scrolls the grid from the top to the bottom over 5 s and prints rendered
frames/s and the blank-cell count 300 ms after it stops.

Read: `review:` (gate < 300 ms), `fling: … frames/s` (gate ≥ 55), `blank cells`
(gate 0), `peak RSS` (gate < 600 MB and < 50 % of the WebView2 number you measure
below), `thumb decode p50/p95`, `lcms p50` (gate < 3 ms per thumb), `monitor:`
(the WCS profile's name and size).

WebView2 baseline (needed for the RAM gate, do it once): run the installed Tauri
Conrod (1.0.7 on this laptop), open Review on job 116, wait for the grid, then
read the private working set in Task Manager (Details → `Conrod.exe`) and paste
it into the table.

### 3b. Grid over a folder without an album

```powershell
.\target\release\conrod-ui-spike.exe --dir "D:\photos\some-folder" --fling
```

Same numbers, but the thumbs are decoded from the folder's own JPEGs (no engine
caches), which is the harder decode case.

### 3c. Loupe at Fit and at 1:1 on a 6000 × 4000 frame

Put one large frame in a folder of its own, then:

```powershell
.\target\release\conrod-ui-spike.exe --dir "D:\photos\big" --loupe --snapshot "$HOME\Desktop\loupe-fit.png"
.\target\release\conrod-ui-spike.exe --dir "D:\photos\big" --loupe --one-to-one --snapshot "$HOME\Desktop\loupe-1to1.png"
```

Read: both PNGs show the picture; the two detection boxes (white, solid 1.5 px)
and the amber dashed AF box track the zoom (Fit vs 1:1) and the pan; the foot
shows the zoom in percent. Press `F`, `Z`, wheel-zoom and drag to check by hand —
the gate is that 1:1 renders and the pan follows the pointer.

### 3d. Chrome, drop and text

```powershell
.\target\release\conrod-ui-spike.exe --dir "D:\photos\some-folder"
```

By hand, on the 1440 × 920 window:

| Check | Pass |
|---|---|
| Drag the 36 px title strip | the window moves, no jump on press |
| Drag each of the 8 edges / corners | the window resizes in that direction; the cursor changes to the matching resize arrow |
| Double-click the title strip | maximise / restore toggles |
| `Win`+arrow snap, then drag | snaps left/right, restores on drag |
| Drag a folder from Explorer onto the window | the console prints `dropped: <path>` and the grid reloads that folder's JPEGs |
| Text at 100 %, 125 %, 150 % (Display → Scale, then restart) | labels crisp, no clipped or missing glyph rows (the vendored femtovg draws glyph runs from whole pixels) |

Then close the window and copy the final metrics block.

## 4. What to paste back

```
CPU / GPU:
Windows build:
Review (job 108):        ____ ms for ____ frames
Fling:                   ____ frames/s, blank cells ____
Peak RSS:                ____ MB (WebView2 baseline: ____ MB)
Thumb decode:            p50 ____ ms, p95 ____ ms
lcms:                    p50 ____ ms
Monitor profile (WCS):   ____
Loupe 6000x4000 at 1:1:  renders / does not
Startup (Slint, cold):   ____ ms (Tauri: ____ ms)
Chrome:                  drag __ resize __ maximise __ (pass/fail each)
Drop:                    path printed __ (pass/fail)
Text 100/125/150 %:      pass / fail (what dropped)
```

## 5. Phase 0 §0C gates

| Gate | Pass | Measured | Verdict |
|---|---|---|---|
| Grid fling, 9,349 frames (job 116) | ≥ 55 fps; no blank cells 300 ms after stop | Spike `--fling` ×3 (PsExec session 1): 53.2 fps cold (266 frames), 85.2 fps (426), 115.6 fps (578) warm; blank cells after 300 ms: 56 in every run; scroll 269008 of 269008 every run | fps PASS warm (cold marginal); blank FAIL as printed (56 ≠ 0, identical every run — needs the user to look: counter artefact or real end-of-grid blanks?) |
| RAM after a full scroll | < 50 % of the WebView2 baseline, absolute < 600 MB | Spike peak RSS after full fling: 511.4 / 540.4 / 526.0 MB (LRU full, 256.0 of 256 MB). WebView2 baseline (installed Tauri 1.0.7, started and closed by script, no grid click): Conrod.exe private 20.2–20.4 MB, WebView2 descendants 328.4–328.9 MB, combined 348.8–349.1 MB at t10/t20 | absolute < 600 MB PASS; < 50 % of baseline FAIL on these numbers (50 % of the combined 349 MB is ~175 MB; spike RSS also exceeds the whole idle baseline) |
| Review open (typed), job 116 | < 300 ms | Spike: 285.5 ms cold first run, 203.3 ms, 202.4 ms (9,349 frames every run) | PASS (all three < 300 ms; cold run close to the line) |
| Loupe 6000 × 4000 at 1:1 | renders; pan ≥ 55 fps | Not run automatically (needs a prepared folder and by-hand pan/zoom) | needs the user (by hand) |
| Chrome | drag / resize / snap / maximise all work | Not run automatically | needs the user (by hand) |
| Drop | folder path received | Not run automatically | needs the user (by hand) |
| Text at 100/125/150 % | crisp, no clipping | Real-app `--snapshot` PNG at the laptop's current 150 % scale (AppliedDPI 144; PNG 2160×1380 physical) rendered crisp and legible (see L72 run below); 100 % and 125 % not checked | needs the user (by hand) for 100/125 % and the restart cycle |
| Colour | monitor profile read; transform applied < 3 ms per thumb | Monitor line every run: `sRGB passthrough (WCS has no default profile for the monitor)`; lcms p50 0.14 / 0.15 / 0.14 ms (n=4870/7069/7969) | PASS on transform time; profile is passthrough only on this display — HDR/wide-gamut checks need the user (by hand) |

If grid or RAM fails: stop the project and fix the Tauri app instead. Any other
failure goes back to the lane as a fix, not a drop.

### L72 automated run (2026-12-11, over SSH; no by-hand checks)

Machine: 12th Gen Intel Core i7-12800H; NVIDIA GeForce RTX 3070 Ti Laptop GPU +
Intel Iris Xe (a Virtual Display Driver is also enumerated); Windows 11 Pro,
build 10.0.26300; displays at 2560×1600 / 2560×1440; current scale 150 %
(AppliedDPI 144). Checkout on the laptop:
`C:\Users\kapsikkum\OneDrive - kapsikkum\Desktop\slint-conrod` (no `.git`;
workspace version 1.0.7, snapshot extracted 2026-12-11 09:01, matching
`feat/slint-ui` a5c41e9). The orchestrator's `cargo build -p conrod-ui --release`
(sh_263cfdd1a001CTIw2gn8EYaz6Q) was still running when this lane started; it
finished 2026-12-11 18:05:14 with `target\release\Conrod.exe` (135,623,168
bytes). No second build was started. `conrod-ui-spike.exe` is the 2026-12-08
build and its crate source is unchanged since (ffc1a7d, 2026-12-08 12:39), so
it was run as-is.

The real app has no `--job` and no `--fling` flag and prints no metrics block
on close (`Conrod --help` checked on the laptop; `crates/conrod-ui/src/main.rs`
usage). The typed review/thumb/lcms/RSS numbers above are therefore the
spike's, run against job 116 (Bathurst Thursday, 9,349 frames) exactly as in
§3a, via `PsExec.exe -i 1` into the console session, three runs, each exiting
on its own in ~7 s:

```
CPU / GPU:                 i7-12800H / RTX 3070 Ti Laptop + Iris Xe
Windows build:             11 Pro 10.0.26300
Review (job 116):          285.5 ms cold, 203.3 ms, 202.4 ms for 9349 frames
Fling:                     53.2 / 85.2 / 115.6 frames/s, blank cells 56 / 56 / 56
Peak RSS:                  511.4 / 540.4 / 526.0 MB (WebView2 baseline: see below)
Thumb decode:              p50 2.80 / 2.72 / 2.79 ms, p95 4.01 / 4.02 / 4.14 ms
lcms:                      p50 0.14 / 0.15 / 0.14 ms
Monitor profile (WCS):     sRGB passthrough (WCS has no default profile for the monitor)
Loupe 6000x4000 at 1:1:    not run — needs the user (by hand)
Startup (Slint, cold):     not measured by eye; spike prints startup 664.1 ms cold,
                           322.9 / 325.4 ms warm (to frames loaded). Real app:
                           main-window handle at 0.52 s (200 ms poll). Tauri: not timed.
Chrome:                    needs the user (by hand)
Drop:                      needs the user (by hand)
Text 100/125/150 %:        150 % crisp in the automated snapshot; rest needs the user (by hand)
```

WebView2 baseline (installed Tauri Conrod 1.0.7, started and closed by script;
the app was not clicked into Review on job 116, so this is its settled
start-up footprint, not a grid-open footprint): at t10 and t20 s,
`Conrod.exe` private 20.4 / 20.2 MB; six `msedgewebview2.exe` descendants
328.4 / 328.9 MB (largest single renderer 222.7 MB); combined private
348.8 / 349.1 MB. The process did not exit on `CloseMainWindow` within 15 s
and was killed by PID (only the PID this run started).

Real app (release `Conrod.exe`), automated only:

- `--page review --snapshot target\gate-L72\attempt-review.png` via PsExec
  session 1: PNG written (2,178,893 bytes; copied back to
  `target/slint/shots/L72/laptop-grid.png` on the dev machine) in ~7.1 s. The
  PNG (2160×1380 physical, 150 % scale) is the Review grid of the resumed
  album (`2026-10-30_Roll-Racing`, 890 photos — the app has no `--job` flag,
  so this is not job 116): every visible cell is filled, labels and badges
  are legible. Deviations seen in this run: stderr panic
  `threads should not terminate unexpectedly` on exit; the process lingered
  (two `Conrod.exe` PIDs with the snapshot command line were still present
  afterwards, and an immediate second snapshot was refused with
  `another Conrod is already using C:\Users\kapsikkum\.conrod: the snapshot was not taken`);
  all processes started by this lane were closed/killed by PID/path afterwards
  and none were left running.
- Normal launch `--page review`, sampled externally: main-window handle at
  0.52 s; private 381.7 MB / working set 399.6 MB (peak 427.6 MB) at +3 s;
  private 568.7 MB / working set 610.2 MB at +13 s (CPU flat).
  `CloseMainWindow` did not exit it within 10 s; killed by PID.

Upgrade test (§6): not run. Checked 2026-12-11 from the laptop:
`releases/download/updater/beta.json` is version 1.0.7 (Tauri-signed,
`Conrod-1.0.7-win64-setup.exe`) and `latest.json` is also 1.0.7 — there is no
signed Slint beta installer/manifest to install. Needs the user/a release:
publish a Slint beta with SLINT_RELEASE set, then §6a–§6d on a clean account.

Still needs the user (by hand), §3c/§3d/§6/§7 and HDR: loupe Fit/1:1 pan and
zoom with detection boxes; chrome drag/resize edges/snap/maximise; folder and
photo drop (overlay, over a sheet); text at 100/125 % (150 % seen crisp);
whether the fling's 56 blank cells are real; cold startup by eye (Slint and
Tauri); Tauri baseline with Review open on job 116; HDR on/off advanced-colour
line and wide-gamut JPEG with colour-manage on/off; OS integration §7a–§7e
(single instance by launch, tray tooltip/click/menu, taskbar progress, drop
overlay); the whole §6 upgrade test once a signed Slint beta exists.

## 6. Upgrade test: the installer and the updater (Phase 8.7)

This is the gate the whole installer-compatibility work exists for. It runs on
the Windows laptop, on a **clean user account** (`Settings → Accounts → Add
account`, then sign in with it) so the Tauri install is the only Conrod on the
machine. The reference is the current Tauri release, `v1.0.5` or whichever is
live when the gate runs.

`docs/dev/installer-compat.md` explains what is supposed to happen; this section
is the steps and the pass/fail list.

### 6a. The current Tauri release, installed as a user would

1. On the clean account, download and run the current release's installer:

   ```powershell
   # from https://github.com/24th-Frame-Media/conrod/releases
   .\Conrod-1.0.5-win64-setup.exe
   ```

2. Confirm the identity the new installer must reproduce. Paste the output into
   the report:

   ```powershell
   $v = Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Conrod"
   $v | Select-Object DisplayName, DisplayVersion, Publisher, InstallLocation, UninstallString | Format-List
   Get-ItemPropertyValue "HKCU:\Software\kapsikkum\Conrod" ""
   Get-ChildItem "$env:LOCALAPPDATA\Conrod" | Select-Object Name
   Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\Conrod.lnk", "$env:USERPROFILE\Desktop\Conrod.lnk"
   ```

   Expected: `DisplayName Conrod`, `Publisher kapsikkum`,
   `InstallLocation "$env:LOCALAPPDATA\Conrod"`, the same path from
   `Software\kapsikkum\Conrod`, and `Conrod.exe`, `resources`, `uninstall.exe`
   in the folder.

3. Start Conrod once, open Bathurst job 108, confirm the grid and the engine
   work, and note the data root (`$env:USERPROFILE\.conrod`): its size, the
   album count and one known setting. That is what must survive.
4. Close Conrod. Pin the Start-menu shortcut to the taskbar and note it — the
   update must preserve the pin.

### 6b. A test manifest that carries the Slint installer (beta channel)

The Tauri client's endpoint is compiled in, so the update leg runs on the
channel that follows `beta.json`: a pre-release build.

1. Publish a Slint test release on beta. On the branch with SLINT_RELEASE set
   (`Settings → Variables`), dispatch **Release (Rust)** with version
   `1.0.6-beta.1`. The `build-windows-slint` job builds the NSIS installer with
   cargo-packager, signs it with the release key and refreshes
   `updater/beta.json`.
2. Confirm the manifest names the Slint installer and carries the format:

   ```powershell
   curl.exe -sSL https://github.com/24th-Frame-Media/conrod/releases/download/updater/beta.json
   ```

   Expected: `"version": "1.0.6-beta.1"` and, under **both** `windows-x86_64`
   and `windows-x86_64-nsis`, a `url` ending `-win64-setup.exe`,
   `"format": "nsis"` and a non-empty `signature`.
3. Install the Tauri client that follows beta.json: the latest `v1.0.5-beta.x`
   pre-release from the current line. (If none is published, use the stable
   client and run step 6c by hand from the downloaded installer — that proves
   the installer, not the download; say so in the report.)

### 6c. Tauri → Slint update

1. In that Tauri client: **Settings → Updates → Check now**. It must offer
   `v1.0.6-beta.1`.
2. Click install and watch the passive installer window go by; the app must
   close, install and **relaunch by itself**.
3. The relaunched app is the Slint window (no WebView2 chrome, the new title
   bar). Check the version in Settings → Updates — `1.0.6-beta.1` — and that
   the grid opens Bathurst job 108 exactly as before.
4. Paste the same registry / folder / shortcuts block as 6a and compare:

   | Check | Pass |
   |---|---|
   | `DisplayVersion` is `1.0.6-beta.1` | |
   | `Publisher` is still `kapsikkum` | |
   | `InstallLocation` is still `%LOCALAPPDATA%\Conrod` | |
   | `%LOCALAPPDATA%\Conrod` holds `Conrod.exe`, `uninstall.exe`, `resources`, `lightroom-plugin`, no Tauri `_up_` folder and no stale files from the old release | |
   | Start-menu and desktop shortcuts launch the new app | |
   | Taskbar pin from 6a still launches the new app | |
   | Data root unchanged (same albums, settings intact) | |
   | `Add/Remove Programs → Conrod → Modify` is absent, `Uninstall` works | |

5. Uninstall, and confirm `%LOCALAPPDATA%\Conrod` is gone, the shortcuts and the
   registry key are gone, and the data root is untouched. Reinstall the Slint
   build from the release for 6d.

### 6d. Slint → Slint update

1. Publish `1.0.6-beta.2` the same way. In the Slint app open **Settings →
   Updates**, and check the automatic check first: delete the record and
   restart, so the launch check runs:

   ```powershell
   notepad "$env:USERPROFILE\.conrod\updates.json"   # set "update_checked_at": 0
   ```

   On the next launch it must check by itself, and only once a day.
2. Check now → `v1.0.6-beta.2` → install. Pass:

   | Check | Pass |
   |---|---|
   | The download shows progress (bytes rise, the sheet does not freeze) | |
   | The passive installer runs and the app relaunches | |
   | Settings → Updates now says up to date | |
   | Data root, albums, settings and model files unchanged | |
   | Installer replaced in place: the install folder still has no leftovers from beta.1 | |

3. Start a **scan** on a folder, then click install. The confirm sheet must ask
   "Stop the scan and update?"; `Cancel` leaves the scan running, `Stop and
   update` stops it and installs. Paste the sheet's text and the result.
4. Portable: unzip `Conrod-1.0.6-beta.2-win64.zip` somewhere, run
   `Conrod.exe`, and check for updates. It must not download an installer: it
   offers the release's installer as a **Download** link instead (the `portable`
   marker beside the exe). Pass/fail plus a screenshot.
5. `latest.json` (stable) must not have moved because of the beta releases:

   ```powershell
   curl.exe -sSL https://github.com/24th-Frame-Media/conrod/releases/download/updater/latest.json
   ```

   Expected: still the newest stable version.

### 6e. What to paste back

```
Tauri release installed:   ______
DisplayName / Publisher:   ______ / ______
InstallLocation:           ______
beta.json version:         ______ (format on both keys: yes/no)
Tauri -> Slint update:     offered __ installed __ relaunched __ (pass/fail each)
Registry after update:     DisplayVersion ______ Publisher ______ InstallLocation ______
Folder after update:       ______ (leftovers?)
Shortcuts (menu/desktop/pin): pass / fail
Data root after update:    intact / changed (what)
Uninstall:                 clean / left ______
Slint -> Slint update:     progress __ install __ relaunch __ (pass/fail)
Confirm sheet:             text "______"; cancel / stop-and-update __
Portable:                  download link only __ (screenshot)
latest.json unmoved:       yes / no
```

## HDR / advanced colour (L30b)
With Windows HDR ("Use HDR") ON for the laptop display, start the Slint app and check stderr for
`passthrough (advanced colour/HDR on)`; turn HDR off and confirm the line goes back to the WCS
profile or `sRGB passthrough`. Photos must not look washed out or double-converted in either mode.
Then a wide-gamut JPEG (Adobe RGB or Display P3, e.g. from a phone or Lightroom export): open it in
the loupe with "Colour-manage previews" ON (Settings → Advanced → Display) and OFF: ON must look
right (not oversaturated/washed), OFF is the unmanaged baseline. Paste both observations.

## OS integration (L60-os)

Single instance, the tray, the taskbar button and folder drop. Run the Slint build from step 2
(or the installed release) in PowerShell 7, with a real album open, and fill the table at the end.

### 7a. Single instance

1. Start Conrod normally and leave it open. Start `Conrod.exe` a second time (double-click the
   shortcut, or `Start-Process .\target\release\Conrod.exe`).
2. Pass: the second process is gone within a second, no second window or error dialog appears,
   and the first window comes to the front.
3. Repeat with the first window **minimised**, then **hidden** (close it with
   `close_to_tray` on, or use the tray's Open/left click first): the second launch restores it
   every time.
4. Separate instances per data folder: `$env:CONROD_HOME = "$env:TEMP\conrod-other";
   .\target\release\Conrod.exe --mock` opens its own window beside the first (the key is the
   data root). Same for `--dev` while the release app runs. Close the extra window.
5. A snapshot run while Conrod is open must say so, not exit silently:
   `.\target\release\Conrod.exe --snapshot "$env:TEMP\x.png"` prints
   `another Conrod is already using <root>: the snapshot was not taken` and exits non-zero.

### 7b. Tray: tooltip during a scan

1. With the app running, the notification area (overflow arrow included) shows the Conrod icon.
   Hover it: tooltip `Conrod · Ready` (`Conrod [DEV] · Ready` for `--dev`).
2. Start a scan on a folder of at least a few hundred photos. Hover the icon while it runs: the
   tooltip reads `Conrod · Running: Culling photos · N%` and N rises.
3. Pause the scan: `Conrod · Paused: Culling photos · N%`. Resume: `Running` again.
4. Let it finish: back to `Conrod · Ready`. Make one scan fail: `Conrod · Error`.
5. Left-click the icon while the window is hidden: the window shows and is focused.
   Right-click: the menu has **Open Conrod** and **Quit**. Quit stops a running scan (no
   "stop the scan?" prompt from the tray) and closes the app; it does not linger in Task Manager.

### 7c. Taskbar progress

1. Start a scan with the window visible: the taskbar button shows a green progress bar at the
   same percent as the scan notice.
2. Pause: the bar turns yellow (`TBPF_PAUSED`). Resume: green.
3. Finish: the bar disappears and the button flashes three times.
4. Minimise the window during a scan: the bar stays on the button. Restore: same state.
5. A model download alone (Settings → AI) leaves the button without a bar: only `Culling`,
   `Identifying` and `Writing` tasks get one.

### 7d. Folder drop

1. Drag a folder over the window (do not release): the drop overlay covers the window:
   a dashed frame 8 px in from the edges, the drop icon, **Drop a folder to scan it** and
   *Photos, or a folder of them*.
2. Drag it back out: the overlay goes.
3. Drop the folder: the overlay goes, the Import sheet opens with that folder in **Folder**, the
   album name following it, and the toast
   `Ready to import <folder name>. Check the options and press Import.`
4. Drop a single photo file instead: the Import sheet opens on the folder that holds it.
5. Drop while any sheet is open (Settings, Export): the sheet closes and the Import sheet opens
   on the folder.

### 7e. What to paste back

```
Single instance:           focus __ restore-from-minimised __ restore-from-hidden __
Second window per root:    yes / no (CONROD_HOME, --dev)
Snapshot while running:    error text "______" exit code __
Tray:                      icon __ tooltip ready __ running __ paused __ error __
Tray click:                shows __ focuses __
Tray menu:                 Open __ Quit __ (stops a scan __)
Taskbar:                   normal __ paused __ clears __ flash __
Drop overlay on hover:     yes / no (screenshot)
Drop folder -> import:     folder __ album follows __ toast __
Drop photo -> its folder:  yes / no
Drop over a sheet:         sheet closes, import opens __
```
