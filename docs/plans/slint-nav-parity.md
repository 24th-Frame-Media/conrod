# Conrod navigation & branding parity spec (React → Slint)

Source of truth: the React/Tauri app in `frontend/` and `crates/conrod-app/` at the 1.0.5 tree
(2026-12-08). Slint target: `docs/plans/slint-port.md`. Every claim below cites `file:line`.
Read this together with the React baseline screenshots in `target/slint/baseline/react/`
(66 PNGs, 33 states × dark/light).

---

## 1. How the user navigates

### 1.1 The screen set and what each is called

`Page` is a union of five renderable pages plus one legacy id
(`frontend/src/lib/types.ts:425`):

```ts
export type Page = 'Library' | 'Scan' | 'Identify' | 'Review' | 'Known vehicles' | 'Settings';
```

`App` holds one `page` state, starting at `Library`
(`frontend/src/App.tsx:59`) and renders exactly Library, Scan, Identify, Review and Settings
(`frontend/src/App.tsx:495-575`). `Known vehicles` is never set by `App`; Known and Benchmark are
reached from inside Settings (`frontend/src/screens/Settings.tsx:15-22,568-594`).

Loupe and Compare are **not pages**. They are `ReviewView`s inside Review
(`frontend/src/screens/Review.tsx:56`, state at `:436`), rendered as an overlay stage over the
grid (`frontend/src/screens/Review.tsx:1384-1400`).

User-visible names:

| Page | What the user sees | Citation |
|---|---|---|
| Library | Screen heading **Albums**, sub `N albums · N photos` | `frontend/src/screens/Library.tsx:195-196` |
| Review | Heading = album label; sub = shoot-type link + `Bursts reviewed: X of Y` | `frontend/src/screens/Review.tsx:1060-1076` |
| Scan | Crumb tail **Import**; live ingest page, or a notice (`… is waiting its turn`, `… stopped at N%`, `… · N read`) | `frontend/src/App.tsx:474`; `frontend/src/screens/Scan.tsx:100-133` |
| Identify | Crumb tail **Identify**; identify worker page | `frontend/src/App.tsx:474`; `frontend/src/screens/Identify.tsx:29-34` |
| Settings | Heading = active nav label (Culling, New imports, AI models, Files and metadata, Lightroom, Maintenance, About Conrod, Advanced) | `frontend/src/screens/Settings.tsx:470`; `frontend/src/lib/settings.mjs:26-33` |

### 1.2 Every way to move between screens

1. **Sidebar → All albums.** The row with the images icon and the album count calls
   `onLibrary` → `setPage('Library')`
   (`frontend/src/components/Sidebar.tsx:34-38`; `frontend/src/App.tsx:484`).
2. **Sidebar → an album row.** Calls `onOpenJob(id)`
   (`frontend/src/components/Sidebar.tsx:41-52`), i.e. `openJob`
   (`frontend/src/App.tsx:409-416`), which sets `jobId` and the page from
   `openJobPage(job, status.activeJob)` (`frontend/src/lib/navigation.mjs:8-12`):
   - no job → `Review`;
   - the album is the active scan → `Scan`;
   - status `queued`, `scanning`, `stopped`, `error` or `incomplete` → `Scan`;
   - everything else (including a finished scan with unreadable frames) → `Review`.
3. **Library card.** Click the card, or focus it and press Enter
   (`frontend/src/screens/Library.tsx:106-107`), → the same `openJob`.
   The card's primary button can instead call unqueue / resume / identify
   (`frontend/src/screens/Library.tsx:97-102,133-134`).
4. **Crumbs in the title bar** (`frontend/src/components/TitleBar.tsx:54-66`):
   - `Library` crumb → `setPage('Library')` from any page
     (`frontend/src/App.tsx:469`);
   - album crumb → `setPage('Review')`, from Review, Scan and Identify alike
     (`frontend/src/App.tsx:472-474`);
   - the last crumb is never a button (`frontend/src/components/TitleBar.tsx:60-62`).
5. **Review mode tabs** Grid / Loupe / Compare (`G` / `E` / `C`)
   (`frontend/src/components/ReviewSidebar.tsx:20-22,28-36`), wired at
   `frontend/src/screens/Review.tsx:1367`. Choosing Loupe also calls `onOpenViewer`
   (`frontend/src/screens/Review.tsx:1367`).
6. **Review toolbar → watch scan.** The "Scan in progress" banner's **Watch scan** button
   → `onWatchScan` → `setPage('Scan')`
   (`frontend/src/screens/Review.tsx:1312-1325`; `frontend/src/App.tsx:544`).
7. **Review pipeline menu → Watch identification**
   (`frontend/src/screens/Review.tsx:954`) → `onWatchIdentify` → `setPage('Identify')`
   (`frontend/src/App.tsx:544`).
8. **Scan/Identify buttons.** Scan notices offer **Library** and **Review what is ready** /
   **Review** (`frontend/src/screens/Scan.tsx:103,118-119,131-132`). Identify passes
   `onLibrary={onReview}` (`frontend/src/screens/Identify.tsx:33`) so its "Library" control goes
   to Review, not Library.
9. **Viewer / Compare close.** Viewer's **Grid G** button (`frontend/src/screens/Viewer.tsx:93-95`)
   and Compare's **Close Esc** button (`frontend/src/screens/Compare.tsx:126`) call `onClose`,
   which is `setView('grid')` (`frontend/src/screens/Review.tsx:1389,1392`).
10. **After a scan finishes.** If the user is on that album's Scan screen, App opens Review
    automatically; if elsewhere it shows a toast with an **Open review** action; if already in
    that Review it does nothing (`frontend/src/App.tsx:113-130`;
    `frontend/src/lib/navigation.mjs:20-25`).
11. **Sidebar footer.** **Import photos** (`Ctrl I`) opens the Import sheet; **Settings** opens the
    Settings page; **Shortcuts** (`?`) opens the keys dialog
    (`frontend/src/components/Sidebar.tsx:59-80`; `frontend/src/App.tsx:488`).
12. **Other Settings entries.** Setup wizard's "Open settings" (`frontend/src/App.tsx:594`);
    the Vision-off card's "set a service up" action opens Settings on the Identification tab
    (`frontend/src/App.tsx:217-222`); that tab request is forgotten when leaving Settings
    (`frontend/src/App.tsx:215`).
13. **Folder drop.** Dropping a folder sets the import draft, opens the Import sheet and toasts
    (`frontend/src/App.tsx:312-316`).
14. **Window controls.** Minimise / maximise-restore / close in the title bar
    (`frontend/src/components/TitleBar.tsx:12-36,77`).

There is **no page segmented control in the title bar** and no page-level tab strip. The only
segmented tabs in the shell are Review's Grid/Loupe/Compare (`frontend/src/components/ReviewSidebar.tsx:28-36`).

### 1.3 Crumb trail per screen state

Built in `frontend/src/App.tsx:468-475`; rendered by `TitleBar` as `Library › …` with `›`
separators (`frontend/src/components/TitleBar.tsx:54-66`). The album crumb always opens Review,
even from Scan/Identify (`frontend/src/App.tsx:472-474`).

| Page state | Crumb trail | Notes |
|---|---|---|
| Library | `Library` | single crumb, plain span (`App.tsx:470`) |
| Settings | `Library › Settings` | Library is a button (`App.tsx:471`) |
| Review, no frame selected | `Library › <album label>` | album button → Review (`App.tsx:472-473`) |
| Review, frame selected | `Library › <album label> › <filename>` | filename crumb is mono (`App.tsx:473`) |
| Scan | `Library › <album label> › Import` | (`App.tsx:474`) |
| Identify | `Library › <album label> › Identify` | (`App.tsx:474`) |

### 1.4 What is hidden / shown per screen

Shell classes at `frontend/src/App.tsx:481-483`: `.shell.has-insp` is added whenever
`page === 'Review'`, `.insp-overlay` when the inspector overlays (compact grid,
`frontend/src/lib/layout.mjs:115`), `.insp-off` when it is hidden, `.side-off` when the sidebar is
hidden.

| Screen | Sidebar | Right pane (inspector) | Filmstrip | Notes |
|---|---|---|---|---|
| Library | yes, with screen `Status` section (`Library.tsx:219-231`) | no (`App.tsx:577`) | no | screen-bar 48 px (`base.css:258`) |
| Review grid | yes, mode tabs + Show/Stars/Label/Facets (`ReviewSidebar.tsx:25-73`) | yes, unless hidden; overlays below 1600 px (`layout.mjs:46,115`) | no | decide strip + grid hint |
| Review loupe | hidden by default (loupe mode), toggle F7 | yes by default | yes | Viewer owns the stage |
| Review compare | same as loupe | same | yes | Compare owns the stage |
| Scan | yes | no | no | layout mode `progress` (`layout.mjs:110`) |
| Identify | yes | no | no | layout mode `progress` |
| Settings | yes | no | no | layout mode `settings` (`layout.mjs:109`) |

Layout modes and which panels exist in each (`frontend/src/lib/layout.mjs:5-16`):

| Mode | Panels that exist at all | Defaults |
|---|---|---|
| library | side | side shown (`layout.mjs:45`) |
| grid | side, insp | insp hidden when window < 1600 px (`layout.mjs:46`) |
| loupe | side, insp, strip | side hidden (`layout.mjs:45`) |
| compare | side, insp, strip | side hidden |
| settings | side | side shown |
| progress | side | side shown |

### 1.5 React baseline PNGs per navigation state

All names below exist twice, `-dark` and `-light`, in `target/slint/baseline/react/`
(66 files). Reach them in the plan's order (`docs/plans/slint-port.md:869-874`).

| Navigation state | Baseline PNG stem |
|---|---|
| Library | `library` |
| Review grid | `review-grid` |
| Review stacks | `review-stacks` |
| Review, expanded burst | `review-burst-expanded` |
| Review, inspector open | `review-inspector` |
| Loupe fit | `viewer-fit` |
| Loupe 1:1 with boxes | `viewer-1to1-boxes` |
| Compare | `compare` |
| Scan running | `scan-running` |
| Identify workers | `identify-workers` |
| Settings, each nav entry | `settings-culling`, `settings-new-imports`, `settings-photo-reading`, `settings-files`, `settings-lightroom`, `settings-maintenance`, `settings-about`, `settings-advanced` |
| AI settings card | `ai-settings` |
| Known | `known` |
| Benchmark | `benchmark` |
| Setup wizard | `wizard` |
| Splash | `splash` |
| Empty library | `empty` |
| What's new | `whatsnew` |
| Shoot settings sheet | `shoot-settings` |
| Shoot statistics sheet | `shoot-stats` |
| Global statistics sheet | `global-stats` |
| Export sheet | `export-sheet` |
| Identifications sheet | `identifications` |
| Lightroom import sheet | `lightroom-import` |
| Menu open | `menu-open` |
| Toast | `toast` |

---

## 2. Shell layout per screen

### 2.1 The window and the outer frame

- Window: 1440 × 920, min 900 × 620, `decorations:false`, background `#0b0b0d`, centred, hidden
  until shown, focused (`crates/conrod-app/tauri.conf.json:10-23`).
- `html` root font-size 14 px, 15 px at ≥ 2400 px (`frontend/src/styles/base.css:78-79`).
- `body` margin 0, background `--bg #0f0f10`, colour `--text #ededed`, overflow hidden,
  14 px/1.5 UI font, plus a 1 px `--line-hover` window edge because the window is undecorated
  (`frontend/src/styles/base.css:81-89`).
- `.app` is a 100 vh column (`frontend/src/styles/base.css:217`), and is given
  `--side-w`, `--insp-w`, `--strip-h` inline by `useLayout`
  (`frontend/src/App.tsx:481`; `frontend/src/state/useLayout.ts:76-80`).
- Inside: TitleBar, then `.shell` (grid), then the overlays (Import, help, drop, wizard,
  What's new, Splash) (`frontend/src/App.tsx:481-596`).
- `.shell` is a grid `var(--side-w) minmax(0,1fr)`, adding `var(--insp-w)` on Review
  (`frontend/src/styles/base.css:474-481`; `frontend/src/App.tsx:483`).
- `.stage` is the centre column, keyed by page so each page re-runs `stage-in .24s`
  (`frontend/src/styles/base.css:471,506`; `frontend/src/App.tsx:494`).

### 2.2 Title bar (exact order, sizes, colours)

`<header class="topbar">` (`frontend/src/components/TitleBar.tsx:48-79`), styled at
`frontend/src/styles/base.css:218-236`:

- Height **40 px** (`--title-h`, `base.css:28`), padding `0 16px`, gap `16px`, background
  `--surface #141415`, bottom border 1 px `--line-soft rgba(237,237,237,.06)`, z-index 20,
  cursor default, user-select none. It is the window drag region
  (`TitleBar.tsx:48-49`).
- **1. Brand** (`TitleBar.tsx:49-52`; `base.css:223-227`): 8 px gap.
  - `.brand-mark` 22 px tall, colour `--brand` (`#e3a83a`; light theme `#a86c0c`,
    `base.css:16,61`), containing the `Mark` SVG (`basics.tsx:97-117`).
  - `h1` wordmark **Conrod**, 16 px (`--fs-lg`), weight 500, margin 0.
- **2. Dev cluster** only when `dev` (`TitleBar.tsx:53`): `DEV` chip + live-reload chip +
  popover (`frontend/src/components/DevStatus.tsx:46-78`); chip styles `base.css:640-678`.
- **3. Crumbs** nav, aria-label "You are here" (`TitleBar.tsx:54-66`; `base.css:228-234`):
  margin-left 8 px, 13 px (`--fs-sm`), colour `--text-mute #85858b`. Separator `›` with 8 px
  margins. Crumb buttons `--text-dim #a1a1a6`, hover `--text` + `--fill-2`. Last crumb
  `.here` is `--text`. `.mono` crumb is 12 px Cascadia Mono.
- **4. Spacer** (`TitleBar.tsx:67`).
- **5. Theme toggle** (`TitleBar.tsx:68-76`): 30 × 30, transparent, `--text-mute`, sun icon in
  dark theme / moon in light, tooltip "Switch to the light/dark theme" (`base.css:235-236`).
- **6. Window controls** (`TitleBar.tsx:12-36,77`): only when undecorated (or mocked). Three
  buttons 46 px wide × full 40 px height, transparent, `--text-dim`; hover `--surface-3`;
  close hover `#c42b1c` with white icon. The group has `margin: 0 -16px 0 4px`, so it bleeds to
  the window edge (`base.css:466-469`). Icons: minimise, maximise/restore, close.
- **7. Top-bar progress** (`TitleBar.tsx:78`; `base.css:222`): only while a task is running or
  paused; absolute, left 0, bottom −1 px, height 2 px, background `--accent`, width =
  task done/total percent.

### 2.3 Left pane (sidebar) contents and grouping

`frontend/src/components/Sidebar.tsx:27-83`, styled at `frontend/src/styles/base.css:475,482-491,292-311`.

Two tiers below:
- **[KEEP]** = parity requirement: entries, grouping, order, what each does, keys.
- **[IMPROVE]** = visual only: spacing, hierarchy, density, polish. Anything changed here must be
  listed as a deliberate deviation and signed off; the React numbers remain the reference.

**[KEEP] Structure, top to bottom**

1. The sidebar is present on every page, shown or hidden by F7 / `\` / the edge button or the
   mode's own default (hidden by default in loupe and compare), with this grouping: screen top
   slot → album navigation → screen filter slot → activity → footer (`Sidebar.tsx:31-81`;
   `layout.mjs:45-47`).
2. `.side-slot` top (`Sidebar.tsx:33`): the screen's own controls. Only Review fills it today
   with Grid/Loupe/Compare mode tabs (`ReviewSidebar.tsx:28-36`). Empty slots are
   `display:none` (`base.css:278`).
3. **All albums** row (`Sidebar.tsx:34-38`): images icon, label, count = album count; opens
   Library; `.on` on the Library page.
4. **Albums** section (`Sidebar.tsx:39-55`):
   - every album, sorted by `created_at` descending (`Sidebar.tsx:29`);
   - each row: status dot, label, frame count;
   - status dot buckets: running/live green-teal, done green, paused/queued/stopped amber,
     failed/error red, otherwise muted (`base.css:304-308`; mapping `Sidebar.tsx:22-24`);
   - `.on` for the album open in Review/Scan/Identify;
   - clicking a row calls `onOpenJob` → `openJob` → `openJobPage`, so a live/queued/stopped/
     errored album opens Scan and the rest open Review (`Sidebar.tsx:45`;
     `App.tsx:409-416`; `navigation.mjs:8-12`);
   - empty text "No albums yet" (`Sidebar.tsx:53`);
   - default open unless an album page is open in a window narrower than 1600 px
     (`Sidebar.tsx:39`; `layout.mjs:24`).
5. Section fold state is remembered per layout mode (`SideSection.tsx:9-42`;
   `layout.mjs:118-119`).
6. `.side-slot` bottom (`Sidebar.tsx:56`): screen filters. Library puts **Status**
   (`Library.tsx:219-231`); Review puts **Show**, **Stars**, **Colour label**, then Facets
   (`ReviewSidebar.tsx:37-72`). Each entry's filtering behaviour is parity.
7. **Activity block** above the footer (`Sidebar.tsx:58`; `App.tsx:485-487`): current job in
   words, status light, step line, progress, `⋯` opens the dashboard popover
   (`base.css:238-255,323`).
8. **Footer** (`Sidebar.tsx:59-80`): **Import photos** (Ctrl I), **Settings** (with the model-
   update dot), **Shortcuts** (`?`). All three entries and their targets are parity.
9. Long album labels are truncated with the full label available on hover
   (`Sidebar.tsx:45,47`).
10. Keys/panes: **F7** toggles the sidebar, **`\`** all panes, the edge button toggles it too;
    the 4 px resizer drags and double-click resets (`useHotkeys.ts:75,77`;
    `App.tsx:489-493`; `PanelResizer.tsx:14,28`).
11. The list scrolls with a stable scrollbar gutter (`base.css:482`).

**[IMPROVE] Visual only (React values to keep as the baseline unless changed on purpose)**

- Width 248 px default, clamp 200..`max(248, 25% vw)`; one width for every screen
  (`layout.mjs:18-20,29,34`; `useLayout.ts:8-9`).
- Background `--surface`, 1 px right border `--line-soft` (`base.css:475`).
- `.side-scroll`: 8 px padding, 16 px bottom, 2 px gap (`base.css:482`).
- Rows: 32 px min-height, 13 px, radius 6, 8 px gap, 0/8 px padding, hover `--fill-2`,
  `.on` `--surface-3` (`base.css:487-490`).
- Section header: 28 px min-height, 12 px, weight 500, 12 px caret rotating −90° → 0°
  (`base.css:292-300`; `SideSection.tsx:32-39`).
- Footer padding 8 px with a top border (`base.css:486`).
- Edge button 16 × 40 (28 × 48 hit area), resizer 4 px (`base.css:492-505`).
- Icons: 15 px in rows, 12 px caret (`Sidebar.tsx:35,61,66,76`; `SideSection.tsx:34`).


### 2.4 Right pane (inspector)

- Rendered only when `page === 'Review'` (`frontend/src/App.tsx:577`).
- Width: **320 px** default; 288 px in a compact loupe/compare; 360 px at ≥ 2400 px. Min 280,
  max `max(320, round(vw*0.3))` (`frontend/src/lib/layout.mjs:21,30,49`).
- `--surface` background, left border `--line-soft`; the border disappears when hidden
  (`base.css:478-479`). Below 1600 px in grid mode it overlays the photos with a shadow
  (`base.css:480-481`; `layout.mjs:115`).
- Its content is a portal: Review renders `<InInspector>` into the `aside.insp`
  (`frontend/src/components/ShellSlots.tsx:5-16`; `Review.tsx:1370-1383`;
  `App.tsx:579`). The React Inspector has FRAME/CULL/SHARPNESS/… sections and its own tabs
  (`frontend/src/styles/screens.css:356-401`).
- 4 px resizer on its left edge (`App.tsx:580`; `base.css:492-495`), double-click resets.
- Edge toggle 16 × 40 chevron, right = `insp-w − 7px` or 0 when hidden
  (`App.tsx:581-584`; `base.css:501-502`).

### 2.5 Centre stage per screen

**Library** (`frontend/src/screens/Library.tsx:191-270`): `.lib` column.
- 48 px `.screen-bar` (`base.css:258-262`): title **Albums** + sub; spacer; search input
  220 px (only with albums); sort `select`; thumbnail-size range slider (5 steps
  200/240/280/340/420, `layout.mjs:122`); **Statistics** ghost button; **Import photos**
  primary button with plus icon.
- Optional red alert line (`Library.tsx:217`).
- Scroll area with two labelled groups, **Needs attention** then **Ready to review**
  (`Library.tsx:249-266`), each a heading `Label · N` and a responsive card grid
  (`library.css:26`). Card: 3:2 cover or placeholder, status chip, `⋯` menu, badge, progress
  bar, name, meta, one primary action, optional hint (`Library.tsx:105-136`).

**Review grid** (`frontend/src/screens/Review.tsx:1057-1366`):
- Toolbar, min-height 48 px, wrapping (`screens.css:104`):
  album title + shoot-type link + reviewed count + selection count
  (`Review.tsx:1060-1076`); pipeline steps pill menu (`Review.tsx:1077-1100`); spacer;
  200 px search; Group and Order selects (hidden under 1400 px container, replaced by the
  View menu, `screens.css:153-154`); View menu; thumbnail-size slider; workflow split button;
  **Shoot** menu (`Review.tsx:1101-1131`).
- Decide strip, 36 px (`Review.tsx:1133-1154`; `screens.css:126`): selected filename (mono),
  Keep, Reject/Undo reject, stars, Select (`S`), Details (`F8`).
- Scan banner / identify banner / bulk bar when applicable
  (`Review.tsx:1311-1344`).
- Grid or stack grid (`Review.tsx:1345-1355`).
- Grid hint, 28 px: `P keep · X reject · 1–5 stars · Tab next burst · ? all keys`
  (`Review.tsx:1363-1365`; `screens.css:147`).

**Review loupe / compare** (`Review.tsx:1384-1400`): an absolute `.review-stage` over the
grid (`screens.css:424`) with the Viewer or Compare in `.stage-main`, then the Filmstrip.
The Viewer shows the frame edge-to-edge with floating zoom tools, Grid/G close button, keeper/
rejected pill, hover arrows and a mono caption (`frontend/src/screens/Viewer.tsx:76-110`).
Compare shows 1/2/4 linked panes with a zoom-tools bar and a Close button
(`frontend/src/screens/Compare.tsx:99-127`).

**Scan** (`frontend/src/screens/Scan.tsx:80-143`): either a notice (queued / stopped / done /
error) or the live ingest page with the flowchart and worker panels
(`IngestScreen`, `Scan.tsx:141-142`).

**Identify** (`frontend/src/screens/Identify.tsx:29-34`): identify body with worker panels,
model, concurrency, errors (`frontend/src/components/IdentifyParts.tsx`).

**Settings** (`frontend/src/screens/Settings.tsx:424-466`; `screens.css:2570-2596`):
- `.settings-body` = 240 px `.settings-nav` + scrollable content.
- Nav: search field, then vertical tab list (8 entries, `settings.mjs:26-33`), 34 px rows,
  active = `--surface-3` (`screens.css:1481-1505`).
- Content: page heading + lede, sections of setting rows, and a bottom
  `.settings-savebar` footer with save state, Discard and Save changes
  (`Settings.tsx:384-396`; `screens.css:2585-2596`).

### 2.6 Filmstrip

- Only in Review when the view is loupe or compare and a frame exists
  (`Review.tsx:1384-1400`).
- It is a bottom section of the Review stage, **not** a shell pane
  (`frontend/src/components/Filmstrip.tsx:44-73`; `screens.css:2795-2815`).
- Height: `stripH` = **120 px** default, 96 compact (< 1600), 140 large (≥ 2400); min 88,
  max `max(88, round(vh*0.25))` (`layout.mjs:22,31,50`). Set inline on `.film`
  (`Filmstrip.tsx:45`).
- Dark `#0b0b0c` background, top border, header row (`Burst N · frames · keepers` and
  `Burst N ›`), horizontal scroller of bursts and 3:2 items (item width
  `max(56, round((stripH − 34) * 1.5))`), selected item 2 px accent border, culled items dimmed,
  keeper/cull badges (`Filmstrip.tsx:45-73`; `screens.css:2801-2815`).
- 4 px top resizer (`Filmstrip.tsx:46`), collapse chevron 32 × 14 px at the top-right
  (`screens.css:2797-2799`), and a reopen button when hidden (`Filmstrip.tsx:37-43`).

### 2.7 Footer / status, toasts, sheets

- There is **no shell-wide footer or status bar**. The persistent status surfaces are the
  title-bar 2 px progress line (`TitleBar.tsx:78`), the sidebar activity block
  (`App.tsx:485-487`) and Review's 28 px grid hint (`Review.tsx:1363-1365`).
- **Toasts** (`frontend/src/state/toast.tsx:13-32`; `base.css:563-572`): fixed bottom-centre
  24 px (80 px while the Settings save bar shows), column-reverse, 8 px gap, z-index 200.
  At most 3 (keeps the last 2 and adds the new one), and a repeated message replaces itself.
  Default 3.2 s, error 6.5 s, with an action at least 10 s. Plate: `--surface-3`, 1 px border,
  padding 12/16, radius 10, shadow, max width `min(640px, 90vw)`. `ok` gets a 6 px green dot;
  `error` uses `#251a1b` background and `#f2b6b8` text (light theme flips,
  `base.css:53-73`).
- **Sheets**: Import (`frontend/src/screens/Import.tsx:96-97`) and What's new
  (`frontend/src/components/WhatsNewSheet.tsx:47-72`) use the shared `Sheet`
  (`frontend/src/components/Sheet.tsx:18-95`): a portal to `body`, `.import-overlay` backdrop
  plus `.import-dialog` with `role=dialog`, `aria-modal`, Esc closes only the top sheet, Tab is
  trapped, focus is restored, backdrop closes only when the press started there.
- **Native dialogs**: Keyboard shortcuts (`basics.tsx:221-233`) and Confirmations
  (`basics.tsx:235-248`) use `<dialog>`; backdrop `rgba(0,0,0,.78)`, dialog radius 14,
  padding 16, 1 px border (`base.css:575-596`). The setup wizard is a hand-rolled modal
  overlay with `role=dialog` (`frontend/src/components/SetupWizard.tsx:195-199`).
- **Splash** is a fixed full-window overlay, above everything (`base.css:599-600`).
- **Drop overlay**: fixed inset 8 px, 2 px dashed border, radius 14, dark translucent fill,
  drop icon 34 + "Drop a folder to scan it" + "Photos, or a folder of them"
  (`App.tsx:591`; `base.css:626-628`).

### 2.8 Toggleable panes and their keys

| Pane | Exists on | Key | Other controls | Citation |
|---|---|---|---|---|
| Sidebar (left) | every page | **F7** | edge chevron button; 4 px resizer | `useHotkeys.ts:75`; `App.tsx:489-493` |
| Inspector (right) | Review only | **F8** | Details button in decide strip; edge chevron; 4 px resizer | `useHotkeys.ts:76`; `Review.tsx:1148-1153`; `App.tsx:577-586` |
| Filmstrip | Review loupe/compare | **F6** | collapse chevron; reopen button; top resizer | `useHotkeys.ts:74`; `Filmstrip.tsx:37-49` |
| All panels | any page | **\\** (backslash) | remembers which were hidden and restores that set | `useHotkeys.ts:77`; `layout.mjs:95-104` |

Sizes are persisted per layout mode in localStorage (`conrod.layout.<mode>`, plus
`conrod.layout.sideW` for the shared sidebar width) (`frontend/src/lib/layout.mjs:69`;
`frontend/src/state/useLayout.ts:8-30,57-94`). Double-clicking any resizer resets that pane
(`PanelResizer.tsx:28`).

### 2.9 Left pane: improvement opportunities

Scope: visual only. Nothing here may remove an entry, change grouping or order, change what a
row does, or change a key (§2.3 [KEEP]). Greycard references are from `/tmp/opencode/greycard`
at `0f3e037`.

1. **One header grid for every section.** Fixed leading column for the caret/icon, title next,
   count and action right-aligned, so titles line up at every depth and counts never move.
   Greycard's `Section` does exactly this (`crates/greycard-slint/ui/controls.slint:295-326`;
   usage in `ui/panel/folders.slint:37-41`). React's header is a single flex button today
   (`frontend/src/components/SideSection.tsx:32-39`).
2. **A row-height ladder instead of one height.** Keep 32 px for the three primary entries
   (All albums, Import, Settings, Shortcuts) and drop album rows to 28 px (greycard's tree rows
   are `control-height − 8`, i.e. 20 px at its 28 px control:
   `ui/panel/folders.slint:55,114`). 1 px list gap as greycard uses (`folders.slint:112`).
3. **Active album reads as selected, not just darker.** Greycard uses the selection fill plus a
   medium-weight name (`folders.slint:116,168-170`); React only swaps the row background
   (`frontend/src/styles/base.css:489`). Keep the status dot.
4. **Reserve the dot column.** Give every album row a fixed 8 px dot slot so labels never
   shift between rows that have a status and rows that do not. A muted/hollow dot for idle
   albums reads quieter than the current solid grey (`base.css:304`).
5. **Counts in one right column.** Tabular figures, muted, right-aligned, width reserved for
   four digits so the column does not jitter while counts change. React already uses
   `tabular-nums` (`base.css:299`).
6. **Elide with a real tip.** Greycard's `NameTip` shows the full name at the pointer after a
   rest, and exposes the path as the accessible description
   (`folders.slint:166-188`). React relies on the native `title` attribute
   (`frontend/src/components/Sidebar.tsx:45`), which is slow and unstyled.
7. **Reveal the active album on open.** Scroll it into view by the least amount, with one row
   to spare (greycard `bring-in`, `folders.slint:60-85`). Visual affordance only; the list
   order stays as it is.
8. **Sticky section headers in the scroll.** Albums stays visible while its list scrolls under
   it; the scroll container already reserves the scrollbar gutter
   (`frontend/src/styles/base.css:482`).
9. **Mode tabs as a compact segmented control.** Icon + label, keycap only when there is room
   (React already hides the kbd below 1600 px, `base.css:277`), matching greycard's `Segmented`
   (`slint-port.md` points at `controls.slint:2457`).
10. **Activity block as one target.** Cap it at two lines, title medium, step muted 12 px, a
    3 px bar, and a chevron instead of the `⋯`; keep the whole block clickable
    (`frontend/src/styles/base.css:238-255`).
11. **Footer rhythm.** Three rows in one group, keycaps right-aligned in a fixed column, the
    Settings update dot aligned to that column, hover fill on the whole row
    (`frontend/src/components/Sidebar.tsx:59-80`).
12. **Edge affordances on hover.** Show the pane chevron only while the shell is hovered or the
    button is focused (React keeps it at opacity .6 permanently,
    `frontend/src/styles/base.css:496-505`), and keep its vertical centre on the pane.
13. **Consistent 4 px rhythm.** Section top margin 8, row padding 0/8, list bottom 16, no
    stray 1–2 px differences (`frontend/src/styles/base.css:292,482,487`).
14. **Keep the neutral accent in the sidebar.** If the plan's amber accent is adopted
    globally, do not paint the active album or status dots with it: amber is the brand and
    warning colour in React (`frontend/src/styles/base.css:3,16-17`), and an amber row would
    read as a warning state.

---

## 3. Hotkeys

One window-level handler (`frontend/src/state/useHotkeys.ts:47-104`). Rules:
- Ignored entirely while a typing target has focus (`input`, `textarea`, `select`,
  `contenteditable`) or while Alt is held (`useHotkeys.ts:55`; `hotkeyScope.mjs:16-18`).
- Enter/Space stay with a focused pressable control inside chrome (toolbar, dialog, sidebar,
  inspector, viewer side panel, zoom tools, stage pills, facets)
  (`useHotkeys.ts:70`; `hotkeyScope.mjs:4-11,21-23`).
- Decision keys are suppressed while a native dialog is open (`useHotkeys.ts:87`).

### 3.1 Global (any page)

| Key | Action | Scope / condition | Citation |
|---|---|---|---|
| `Ctrl/Cmd+I` | Open Import sheet | always, no shift | `useHotkeys.ts:57` |
| `Ctrl/Cmd+A` | Select every frame in the current filter | Review only, no shift, no open dialog | `useHotkeys.ts:58` |
| `Ctrl/Cmd+Z` | Undo the last decision | Review only | `useHotkeys.ts:60-65` |
| `Ctrl/Cmd+Shift+Z` | Redo | Review only | `useHotkeys.ts:60-65` |
| `Esc` | Close overlays: help or Import first; else close loupe and run Review's escape | any page | `App.tsx:452-456`; `useHotkeys.ts:71` |
| `?` | Toggle the Keyboard shortcuts dialog | always | `useHotkeys.ts:72` |
| `+`, `=`, `-`, `_` | Bigger/smaller grid cells (Library albums; Review grid bursts) | no dialog; returns handled only if a grid took it | `useHotkeys.ts:73`; `App.tsx:462-466` |
| `F6` | Toggle filmstrip | always | `useHotkeys.ts:74` |
| `F7` | Toggle sidebar | always | `useHotkeys.ts:75` |
| `F8` | Toggle inspector | always | `useHotkeys.ts:76` |
| `\` | Hide all panels / restore them | no dialog | `useHotkeys.ts:77` |

### 3.2 Review only (grid, loupe and compare)

| Key | Action | Citation |
|---|---|---|
| `Tab` / `Shift+Tab` | Next / previous burst | `useHotkeys.ts:80` |
| `→` / `J` | Next frame in burst (held key continues) | `useHotkeys.ts:81` |
| `←` / `K` | Previous frame | `useHotkeys.ts:82` |
| `↓` | Next burst | `useHotkeys.ts:83` |
| `↑` | Previous burst | `useHotkeys.ts:84` |
| `0`–`5` | Set that many stars (`0` clears back to the measured rating) | `useHotkeys.ts:88` |
| `X` / `Delete` | Cull | `useHotkeys.ts:89` |
| `P` | Keep (clear if already kept) | `useHotkeys.ts:90` |
| `U` | Clear keeper/reject and stars | `useHotkeys.ts:91` |
| `B` | Keep this frame, cull its stack | `useHotkeys.ts:92` |
| `Shift+B` | Cull the whole stack | `useHotkeys.ts:92` |
| `S` | Enter/leave multi-select | `useHotkeys.ts:93` |
| `N` | Next undecided frame/burst | `useHotkeys.ts:94` |
| `Enter` | Open focused photo, or expand a closed stack | `useHotkeys.ts:95`; `Review.tsx:615-620` |
| `Space` | Open the loupe | `useHotkeys.ts:96` |
| `G` | Grid view | `useHotkeys.ts:97` |
| `E` | Loupe view | `useHotkeys.ts:98` |
| `C` | Compare view | `useHotkeys.ts:99` |

In Review, `Esc` first clears a multi-selection, then leaves loupe/compare for the grid, then
collapses the expanded burst (`Review.tsx:621-625`).

### 3.3 Viewer (loupe) keys

Own window listener (`frontend/src/screens/Viewer.tsx:35-68`), skipped for typing fields and for
Space/Enter on a focused pressable (`zoomKeyIgnored`, `hotkeyScope.mjs:30-33`).

| Key | Action |
|---|---|
| `L` | Toggle box labels |
| `O` | Toggle outlines/boxes |
| `Z` or `Space` | Toggle 1:1 zoom |
| `+` / `=` | Zoom in |
| `-` / `_` | Zoom out |
| `F` | Cycle focus through detection boxes |
| `Home` / `End` | First / last frame of the burst |

### 3.4 Compare keys

Own window listener (`frontend/src/screens/Compare.tsx:75-90`):

| Key | Action |
|---|---|
| `Z` or `Space` | Toggle zoom on the focused pane |
| `+` / `=` / `-` / `_` | Zoom the focused pane |
| `L` | Toggle labels on every pane |
| `O` | Toggle boxes |
| `F` | Cycle box focus on every pane |

Mouse: panes share zoom/pan; clicking a pane focuses it (`Compare.tsx:40,64-66,103-104`).

### 3.5 Other keyboard scopes

| Scope | Keys | Citation |
|---|---|---|
| Settings nav | `↑`/`↓` move (wrapping), `Home`/`End` jump | `frontend/src/screens/Settings.tsx:370-382` |
| Library card | `Enter` opens the album | `frontend/src/screens/Library.tsx:106-107` |
| Sheet / dialog | `Esc` closes the top sheet; `Tab`/`Shift+Tab` trapped | `Sheet.tsx:59-75`; `basics.tsx:182-192` |
| Wizard | `Esc` skips, `Enter` advances (except inside a button/select/link/textarea) | `frontend/src/components/SetupWizard.tsx:177-188` |

---

## 4. Startup flow

1. **Splash is an overlay, not a screen.** It is always mounted at the end of the app tree
   (`frontend/src/App.tsx:596`) over the already-rendered shell, and fades out
   (`opacity 0`, `pointer-events none`) when `eng.ready && startup.settled`
   (`frontend/src/App.tsx:596`; `frontend/src/styles/base.css:599-600`).
2. **Startup state** (`frontend/src/state/useStartup.ts:22-52`): listen for the
   `startup-progress` event, read `startup_status` on mount and every 600 ms until `ready`,
   keep the newest snapshot. A 5 s limit (`STARTUP_LIMIT_MS`,
   `frontend/src/lib/startup.mjs:9`) settles it even if the engine is stuck. Settled =
   status unavailable, or `ready`, or the limit passed (`startup.mjs:80-82`).
3. **Splash contents** (`frontend/src/components/basics.tsx:134-180`;
   `frontend/src/styles/base.css:599-625`):
   - 440 px card, surface background, 1 px border, radius 14, padding `24px 28px 20px`,
     two-column grid (mark | name/version).
   - 56 px amber brand mark.
   - Wordmark `conrod` at 28 px, weight 400, with the `con` part weight 500
     (`basics.tsx:144`; `base.css:603-604`).
   - Version `v{version}` (or `v{version} · dev`) in muted 12 px
     (`basics.tsx:145`; `frontend/src/lib/devInfo.mjs:41`).
   - In dev: a `DEV` chip and "Separate copy: its data is in `<home>`"
     (`basics.tsx:147-152`; amber-tinted strip, `base.css:657-662`).
   - Status block `role=status`: headline (`status.label`, or `Starting`), `done / total`
     count, and the model name + size when a step names a model
     (`basics.tsx:153-164`; `startup.mjs:36-50,63-66`).
   - 4 px progress bar: indeterminate sweep (1.5 s) until the engine reports a total, then
     determinate width `round(done/total*100)%` (`basics.tsx:165-167`; `base.css:613-615`).
   - Up to 5 finished steps (`STARTUP_MAX_VISIBLE`, `startup.mjs:7`), newest last: green
     check 12 px, or an amber `!` for a step that did not finish; label plus 2-line-clamped
     detail (`basics.tsx:168-176`; `startup.mjs:68-77`).
   - Mock steps when `?mock=1`: Opening your library, Checking for unfinished scans,
     Checking models, Looking for ExifTool, Checking the graphics card, then Ready
     (`startup.mjs:84-105`).
4. **Setup wizard trigger** (`frontend/src/state/useWizard.ts:24-34`): once the engine is ready
   and only once, it auto-opens when
   `shouldAutoOpenWizard({profile, albums, whatsNewSeen})`
   (`frontend/src/lib/wizard.mjs:158-161`): profile not `done`, zero albums, and What's New
   never seen. A forced `?mock=1&wizard=1` also opens it. When it auto-opens it marks What's
   New seen, so the two never stack (`useWizard.ts:31`; `App.tsx:97`).
   Five steps: What you shoot · People and reading · How picky · This computer · All set
   (`wizard.mjs:10-18`), rendered as a modal overlay
   (`frontend/src/components/SetupWizard.tsx:195-199`).
5. **First screen is Library** (`frontend/src/App.tsx:59`), visible under the splash until it
   fades.
6. **What's New trigger** (`frontend/src/state/useWhatsNew.ts:30-55`): opens when the current
   app version has an entry and the last-seen version is older, or when Settings asks. It is
   muted while the wizard takes its place. `App` shows it only when
   `whatsNew.open && wizard.decided && !wizard.open` (`frontend/src/App.tsx:595`).
   Seen version is stored under `conrod:whats-new-seen` (`frontend/src/lib/whatsNew.mjs:4`).

---

## 5. Branding

### 5.1 The mark

One SVG mark, drawn in code as `Mark` (`frontend/src/components/basics.tsx:97-117`): a forged
connecting rod at 35°, unequal eyes, split big end, I-beam slot, with a mask that keeps the
bores and slot transparent. `fill="currentColor"`, so the container sets the colour.
Source artwork: `crates/conrod-app/icons/conrod-mark.svg:1-20` (amber gradient version).

| Where shown | Size | Colour | Citation |
|---|---|---|---|
| Title bar `.brand-mark` | 22 px tall | `--brand` `#e3a83a` (light `#a86c0c`) | `TitleBar.tsx:50`; `base.css:225` |
| Splash `.splash-mark` | 56 px tall | `--brand` | `basics.tsx:142`; `base.css:602` |
| Favicon | 64 × 64 viewBox, rounded slate tile + amber mark | slate gradient + amber gradient | `frontend/public/favicon.svg:1-27` |
| App icons | see 5.3 | slate tile + amber mark | `crates/conrod-app/icons/conrod.svg:1-29` |

### 5.2 Wordmark and fonts

- Title bar: **Conrod** (capital C), `h1`, 16 px, weight 500
  (`TitleBar.tsx:51`; `base.css:226`).
- Splash: **conrod** (lowercase), 28 px, weight 400, `con` bold at weight 500
  (`basics.tsx:144`; `base.css:603-604`).
- UI font `--ui`: `"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, sans-serif`,
  base 14 px (`frontend/src/styles/base.css:31,78,83`).
- Mono font `--mono`: `"Cascadia Mono", "JetBrains Mono", Consolas, "Courier New", monospace`,
  used for filenames, paths, EXIF figures and keycaps (`base.css:32-33`).
- No custom/bundled display font is used for the wordmark: it is the UI font at the sizes above.

### 5.3 Window title

- Static window title **Conrod** (`crates/conrod-app/tauri.conf.json:13`) and document title
  **Conrod** (`frontend/index.html:1`).
- At runtime `document.title = windowTitle('Conrod', eng.dev)` → **Conrod [DEV]** in dev mode
  (`frontend/src/App.tsx:104`; `frontend/src/lib/devMode.mjs:10,18-21`). The `[DEV]` is a
  **suffix**, not a prefix.

### 5.4 Icons (all under `crates/conrod-app/icons/`)

| File | Size | Use |
|---|---|---|
| `conrod.ico` | multi-size Windows icon (67 KB) | Tauri bundle icon, `tauri.conf.json:49-52`; plan uses it for `winresource` (`slint-port.md:387`) |
| `conrod.png` | 1024 × 1024 | Tauri bundle icon (`tauri.conf.json:50-51`) |
| `conrod.svg` | 1024 × 1024 vector | source artwork: slate rounded tile (`rx 226`), sheen, 1 px inner stroke, amber mark |
| `conrod-mark.svg` | 256 × 256 | mark only, amber gradient |
| `conrod-dev.ico` | multi-size Windows icon (69 KB) | dev-badged icon (README: dev mode "app/tray icon is badged", `README.md:303`) |
| `conrod-dev.png` | 256 × 256 | dev-badged icon |
| `conrod-dev-16/24/32/48/64/128/256/512.png` | 16, 24, 32, 48, 64, 128, 256, 512 | dev-badged icon set (generated by `make_dev_icon.py`) |

Dev badge: a `DEV` chip in amber (`--brand` background, `--on-brand` text, radius 6,
12 px, `base.css:640-642`), plus a 2 px amber hairline across the top of the title bar and
splash in dev (`base.css:653-656`).

### 5.5 Splash art

No bitmap splash art: the splash is the 56 px vector mark + lowercase wordmark + version +
startup status on a surface card over the `--bg` backdrop (`basics.tsx:140-179`;
`base.css:599-625`). The dev variant adds the amber top hairline and the data-home strip.

---

## 6. Plan deviations (React is the parity bar)

Each item: what the plan says, what React does, where.

1. **Title-bar height.** Plan says TitleBar **36 px** (`docs/plans/slint-port.md:504`).
   React's `--title-h` is **40 px** (`frontend/src/styles/base.css:28`).
2. **Page segmented in the title bar.** Plan puts a page segmented control
   `Library · Review · Loupe · Compare · Scan · Identify` in the TitleBar
   (`slint-port.md:504`). React's TitleBar has no page switch at all
   (`frontend/src/components/TitleBar.tsx:47-79`); the only segmented tabs are Review's
   Grid/Loupe/Compare, in the sidebar's top slot
   (`frontend/src/components/ReviewSidebar.tsx:20-36`).
3. **Segmented contents.** Plan's segment mixes pages and views and includes Library, Scan and
   Identify (`slint-port.md:504`). React's segment is exactly Grid/Loupe/Compare
   (`ReviewSidebar.tsx:20-22`); Library/Scan/Identify are reached from the sidebar, crumbs and
   buttons (`App.tsx:409-416,468-475`; `Sidebar.tsx:34-52`).
4. **App menus in the TitleBar.** Plan: "app menus via `ContextMenuArea` (copy every item from
   `TitleBar.tsx`)" (`slint-port.md:504-505`). React's TitleBar contains no menu
   (`TitleBar.tsx:47-79`); the menus are in the Review toolbar
   (`Review.tsx:1077-1131`), the Library card overflow (`Library.tsx:115-127`) and the
   activity dashboard (`base.css:313-380`).
5. **Health badge in the TitleBar.** Plan puts it there (`slint-port.md:505`). React computes
   `health = healthStatus(...)` in App and passes it to the sidebar's ActivityBlock
   (`frontend/src/App.tsx:213,485-487`); the TitleBar receives no health prop
   (`TitleBar.tsx:40-43`).
6. **Crumbs missing from the plan's TitleBar.** Plan's TitleBar spec lists brand, segmented,
   menus, health, theme, window buttons (`slint-port.md:504-507`) but never mentions the crumb
   trail. React's title bar is mostly crumbs (`TitleBar.tsx:54-66`), fed by
   `App.tsx:468-475`, and they are the primary "where am I / go back" navigation.
7. **Pane shortcuts swapped.** Plan: F6 left pane, F7 right pane, F8 filmstrip
   (`slint-port.md:149`, repeated at `:509`). React: **F6 filmstrip, F7 sidebar, F8 inspector**
   (`frontend/src/state/useHotkeys.ts:74-76`).
8. **Tab hides panes.** Plan: Tab hides/restores all panes (`slint-port.md:149`, `:509`).
   React: **`\`** hides/restores all panels (`useHotkeys.ts:77`), and **Tab** is "done with this
   burst → next burst" in Review (`useHotkeys.ts:80`).
9. **Pane widths.** Plan: left 240 px, right 334 px (`slint-port.md:147`, filmstrip details
   `:148`). React: sidebar **248 px** default, inspector **320 px** (288 compact loupe/compare,
   360 at ≥ 2400 px) (`frontend/src/lib/layout.mjs:20-22,49`).
10. **Pane clamps.** Plan: left `200..w/3`, right `280..w/3`, filmstrip `60..h/3`
    (`slint-port.md:147-148`). React: side `200..max(248, 25% vw)`, inspector
    `280..max(320, 30% vw)`, filmstrip `88..max(88, 25% vh)`
    (`layout.mjs:29-31,34-36`).
11. **Filmstrip height.** Plan: photo height default 91 px, 60..h/3 (`slint-port.md:66,148`).
    React: the strip panel is **120 px** default (96 compact, 140 large); the item width is
    derived from it as `max(56, (stripH − 34) * 1.5)` (`layout.mjs:22,31,50`;
    `frontend/src/components/Filmstrip.tsx:55`).
12. **Persistence.** Plan says pane sizes go to `ui-prefs.json` (`slint-port.md:150`, and
    §2.7 `:286-289`). React keeps them per layout mode in localStorage
    (`conrod.layout.<mode>`, `conrod.layout.sideW`) (`frontend/src/lib/layout.mjs:69`;
    `frontend/src/state/useLayout.ts:8-30`).
13. **Section headers.** Plan: every pane is UPPERCASE 11 px semibold, letter-spacing 0.8 px,
    with a 16 px icon (`slint-port.md:151-153`). React's `SideSection` is sentence-case 12 px
    weight 500 with a 12 px chevron and no uppercase/letter-spacing
    (`frontend/src/components/SideSection.tsx:19-43`;
    `frontend/src/styles/base.css:292-300`).
14. **Accent colour.** Plan makes Conrod amber the interactive accent
    (`slint-port.md:82-84,95-98,130-132`). React's interactive accent is neutral
    `#ededed`; amber is reserved for the brand mark and warnings
    (`frontend/src/styles/base.css:3,9-10,16-17`). This changes primary buttons, focus,
    links, progress fills, selection rings and stars.
15. **Themes.** Plan: three themes Charcoal/Grey/Light, old values `dark→charcoal`,
    `light→light` (`slint-port.md:82-84`). React has only **dark** and **light**
    (`frontend/src/lib/theme.mjs:3-24`; `base.css:5-73`).
16. **Theme toggle.** Plan: title-bar toggle flips Charcoal ↔ Light (`slint-port.md:83`).
    React flips **dark ↔ light** with a sun/moon button
    (`frontend/src/components/TitleBar.tsx:46,68-76`).
17. **Control height.** Plan: **28 px** ("React used 32 → tighter") (`slint-port.md:143`,
    `:411`). React: 32 px for sidebar rows and 48 px bar controls are the norm
    (`base.css:487`, `:262`); only mode tabs are 28 px (`base.css:273`).
18. **Radii.** Plan: 4 (controls) / 6 (cards, chips) / 10 (sheets) (`slint-port.md:142`).
    React: 6 (tags, keycaps) / 10 (buttons, inputs, menus) / 14 (cards, dialogs, panels)
    (`frontend/src/styles/base.css:20-21`).
19. **Base font size.** Plan: `default-font-size: 13px` (`slint-port.md:139`, `:503`).
    React: root **14 px**, 15 px at ≥ 2400 px (`base.css:78-79`).
20. **Type scale.** Plan: 11/12/13/15/18 (`slint-port.md:139`). React:
    12/13/14/16/20/24/28 (`base.css:24-26`).
21. **Icon size.** Plan: one 16 px icon size (`slint-port.md:143`). React's `Icon` defaults to
    16 but every call site can and does pass other sizes (12, 13, 14, 15, 20, 26, 30, 34), e.g.
    sidebar 15 (`Sidebar.tsx:35,61,66,76`), title bar window controls default 16
    (`TitleBar.tsx:31-33`), drop overlay 34 (`App.tsx:591`).
22. **Toast duration.** Plan: 4 s (`slint-port.md:166`). React: 3.2 s default, 6.5 s for errors,
    at least 10 s when the toast has an action (`frontend/src/state/toast.tsx:13,16`).
23. **Settings as a sheet.** Plan lists Settings among the sheets and maps it to a
    greycard-style left list + content sheet (`slint-port.md:158-161,177`). React's Settings is
    a **full page** in the centre stage, with its own 240 px nav and save bar
    (`frontend/src/App.tsx:572-575`; `Settings.tsx:424-466`; `screens.css:2570-2596`).
24. **Loupe and Compare as pages.** Plan treats Viewer (loupe) and Compare as separate screens
    with the page segmented (`slint-port.md:169-174,504`). React keeps them as `ReviewView`
    states inside Review, overlaid on the grid, with the same Review page/crumbs/inspector
    (`frontend/src/screens/Review.tsx:56,436,1384-1400`).
25. **Review sidebar sections.** Plan: ALBUM, SHOOT, GROUPING, NAVIGATOR (`slint-port.md:172`).
    React's Review sidebar is mode tabs, Show, Stars, Colour label, Facets
    (`frontend/src/components/ReviewSidebar.tsx:25-73`).
26. **Filter bar replaces Facets.** Plan replaces the React Facets panel with a chip filter bar
    above the grid (`slint-port.md:154-157`). React keeps Facets as a sidebar section
    (`ReviewSidebar.tsx:71`; `Review.tsx:1369`).
27. **Library sidebar sections.** Plan: LIBRARY (all albums, queue), TOTALS (+ "View
    statistics…"), WATCH (`slint-port.md:171`). React shows All albums + Albums in the shared
    sidebar and the Library screen adds only a **Status** filter section; statistics is a
    button in the Library screen bar, not a sidebar section
    (`Sidebar.tsx:32-57`; `Library.tsx:213,219-231`).
28. **Startup order.** Plan: `startup → splash → setup wizard if needed → Library`
    (`slint-port.md:510`). React mounts the Library shell immediately and overlays the splash
    until ready; the wizard and What's New then compete for the first overlay, with What's New
    suppressed while the wizard shows (`App.tsx:59,592-596`; `useWizard.ts:24-34`;
    `useWhatsNew.ts:42-55`).
29. **Dev title.** Plan: title with a `[DEV]` **prefix** (`slint-port.md:500-501`). React:
    `Conrod [DEV]` suffix (`frontend/src/lib/devMode.mjs:18-21`; `App.tsx:104`).
30. **Window/canvas background.** Plan: `background: Theme.tones.canvas`, canvas `#0f0f0f`
    (`slint-port.md:91,500`). React: window background `#0b0b0d`
    (`tauri.conf.json:19`) and body `--bg #0f0f10` (`base.css:6`).
31. **Resize hot zones.** Plan: 5 px edge TouchAreas (`slint-port.md:507`). React's panel
    resizers are 4 px (`PanelResizer.tsx:14`; `base.css:492-495`).
32. **Hotkey map omissions.** Plan's hotkey list (`slint-port.md:511-514`) names arrows, 0–5,
    X/Del, P, U, B, Shift+B, N, G, E, C, Tab, Enter, Space, Ctrl+Z/Ctrl+Shift+Z, Escape, F6/F7/F8
    and viewer keys, but omits `Ctrl+I` import, `Ctrl+A` select all, `S` multi-select, `\` all
    panels and `?` help, all of which React has
    (`frontend/src/state/useHotkeys.ts:57-58,72,77,93`).

---

## 7. Checklist for a reviewer (tick against Slint snapshots)

- [ ] Title bar 40 px (or a documented, approved change), with the same order: mark → wordmark → dev cluster → crumbs → spacer → theme toggle → window controls → 2 px progress line.
- [ ] Brand mark 22 px, amber `#e3a83a` in dark, `#a86c0c` in light; wordmark "Conrod" 16 px/500.
- [ ] Crumb trail matches §1.3 for Library, Settings, Review (no frame), Review (frame), Scan, Identify.
- [ ] Album crumb opens Review from Scan and Identify too.
- [ ] Last crumb is not clickable; filename crumb is mono.
- [ ] Left pane **[KEEP]**: All albums → Library with its count; Albums newest first with status dot, label, frame count, active state, empty text; fold state per mode; screen slots (Review mode tabs; Library Status; Review Show/Stars/Colour label/Facets); activity block above the footer; footer Import/Settings/Shortcuts; album click routing via `openJobPage`; F7, `\`, edge toggle, 4 px resize + double-click reset.
- [ ] Left pane **[IMPROVE]**: every spacing/hierarchy/density change from §2.9 is approved and listed as a deviation; none changes an entry, grouping, order, action or key.
- [ ] Sidebar footer has Import photos (`Ctrl I`), Settings (update dot when a model update waits), Shortcuts (`?`).
- [ ] Activity block sits above the footer and opens the dashboard popover.
- [ ] Review mode tabs Grid (`G`) / Loupe (`E`) / Compare (`C`) sit in the sidebar top slot, not in the title bar.
- [ ] Inspector exists only on Review; default 320 px; overlays below 1600 px in grid; F8 toggles it.
- [ ] Filmstrip only in loupe/compare; 120 px default (96 compact, 140 large); 88 min, 25 % vh max; F6 toggles it; item width derives from height.
- [ ] F6 = filmstrip, F7 = sidebar, F8 = inspector, `\` = all panels (not Tab).
- [ ] Tab in Review moves to the next burst; Shift+Tab the previous.
- [ ] `Esc` closes help/Import first, then the loupe, then the expanded burst.
- [ ] Every hotkey in §3 exists with the same scope and the same typing-field suppression.
- [ ] Library screen heading is "Albums"; Review heading is the album label; Scan crumb is "Import"; Identify crumb is "Identify".
- [ ] Settings is a page with a 240 px vertical nav of 8 entries and a bottom save bar (or the plan's sheet change is explicitly approved).
- [ ] Splash shows the 56 px mark, lowercase "conrod" wordmark, version, headline, `done / total`, model name/size, bar and up to 5 steps; it leaves on ready or after 5 s.
- [ ] Wizard auto-opens only on a fresh install (no finished profile, 0 albums, What's New unseen) and suppresses What's New.
- [ ] What's New opens once per new version, after the wizard decision, and from Settings → About.
- [ ] Toasts are bottom-centre, max 3, duplicate-replacing, 3.2 s / 6.5 s error / ≥ 10 s with action.
- [ ] Window title "Conrod" (suffix "[DEV]" in dev), favicon `favicon.svg`, app icon `conrod.ico`/`conrod.png`, dev icons badged.
- [ ] Dark/light themes both snapshotted; no third theme unless the change is approved.
- [ ] 1440 × 920 default, 900 × 620 minimum, frameless with drag, resize, snap, double-click maximise.
- [ ] All 33 baseline states from §1.5 have a matching Slint snapshot, in both themes.

## 8. Resolution (orchestrator, 2026-12-08)

Rule: navigation, structure and behaviour follow React; the visual language follows the user's
earlier decisions (tighter, greycard-like, amber, three themes).

Follow React (plan text is overridden): 1, 2, 3, 4, 5, 6 (title bar = React TitleBar), 7, 8, 32
(hotkeys exactly as useHotkeys.ts, incl. F6 strip / F7 side / F8 inspector, `\` hides panes, Tab =
next burst, Ctrl+I, Ctrl+A, S, ?), 9, 10, 11 (pane defaults, compact/large variants and clamps as
React), 12 (persist per-mode sizes like React's localStorage keys, stored in ui-prefs.json), 22
(toast durations 3.2 s / 6.5 s error / >=10 s with action), 23 (Settings is a full page with 240 px
nav + save bar, not a sheet), 24 (Loupe/Compare are Review subviews; crumbs/back as React), 25, 26,
27 (sidebar sections and contents as React; visual polish allowed per left-pane rule), 28 (shell
mounts under the splash overlay), 29 (window title `Conrod [DEV]`), 31 (4 px resizers).

Keep plan (deliberate design decisions): 14 (amber interactive accent), 15 (Charcoal/Grey/Light),
16 (title-bar toggle flips the current dark theme <-> Light; the dark theme last chosen in
Settings, default Charcoal, is remembered), 17, 18, 19, 20, 21 (tighter greycard sizing scale),
30 (canvas token). 13: left pane may improve; use sentence-case 12 px headers like React unless the
Sonnet visual review prefers otherwise. Deliberate divergence (L70fixC): the Slint-only Display
card (theme, colour-managed previews, thumbnail widths) tops Settings → Advanced, ahead of
React's Identify workflow first; it is where the three themes of item 15 are chosen.

Plan items listing Library/Scan/Identify as pages remain reachable the way React reaches them
(sidebar/toolbar/menus), never via a title-bar segmented.
