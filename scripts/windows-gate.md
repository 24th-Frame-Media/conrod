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
  album (Bathurst job 108 is the reference). If there is none, use the
  `--dir` fallback in step 3.
- The build needs no Nix, no Node, no Tauri.

## 1. Get the code onto the laptop

The `feat/slint-ui` branch is local to the dev machine and is NOT pushed (no
push happens without your approval). Pick one:

- **Zip (default)**: copy `target/windows-gate/conrod-slint-ui.zip` from the dev
  machine, then:
  ```powershell
  Expand-Archive conrod-slint-ui.zip -DestinationPath conrod-spike
  cd conrod-spike
  ```
- **Branch, only if you approve the push**: ask the orchestrator to push
  `feat/slint-ui`, then:
  ```powershell
  git clone https://github.com/24th-Frame-Media/conrod.git conrod-spike
  cd conrod-spike
  git switch feat/slint-ui
  ```

The zip is a snapshot; re-request it after any lane merges into the branch.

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

## 3. The runs

Each run prints its metrics when the window closes; the `--fling` run closes
itself. Copy the whole console block for each into the report.

### 3a. Grid over the real album (Bathurst job 108)

```powershell
.\target\release\conrod-ui-spike.exe --job 108 --fling
```

What it does: opens the real engine (`Desktop::open` on `%USERPROFILE%\.conrod`),
dispatches `review` for the album, prints `review: N frames in X ms`, then
scrolls the grid from the top to the bottom over 5 s and prints rendered
frames/s and the blank-cell count 300 ms after it stops.

Read: `review:` (gate < 300 ms), `fling: … frames/s` (gate ≥ 55), `blank cells`
(gate 0), `peak RSS` (gate < 600 MB and < 50 % of the WebView2 number you measure
below), `thumb decode p50/p95`, `lcms p50` (gate < 3 ms per thumb), `monitor:`
(the WCS profile's name and size).

WebView2 baseline (needed for the RAM gate, do it once): install/run the current
Tauri Conrod release, open Review on Bathurst job 108, wait for the grid, then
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
Chrome:                  drag __ resize __ maximise __ (pass/fail each)
Drop:                    path printed __ (pass/fail)
Text 100/125/150 %:      pass / fail (what dropped)
```

## 5. Phase 0 §0C gates

| Gate | Pass | Measured | Verdict |
|---|---|---|---|
| Grid fling, 6,912 frames | ≥ 55 fps; no blank cells 300 ms after stop | | |
| RAM after a full scroll | < 50 % of the WebView2 baseline, absolute < 600 MB | | |
| Review open (typed), job 108 | < 300 ms | | |
| Loupe 6000 × 4000 at 1:1 | renders; pan ≥ 55 fps | | |
| Chrome | drag / resize / snap / maximise all work | | |
| Drop | folder path received | | |
| Text at 100/125/150 % | crisp, no clipping | | |
| Colour | monitor profile read; transform applied < 3 ms per thumb | | |

If grid or RAM fails: stop the project and fix the Tauri app instead. Any other
failure goes back to the lane as a fix, not a drop.
