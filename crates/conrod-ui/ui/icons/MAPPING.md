# Icon map: React (`frontend/src`) to Lucide

Every icon the React UI draws comes from one set: `frontend/src/components/basics.tsx`
(`PATHS`, exported as `IconName`) plus the inline chevron in
`frontend/src/screens/AiSettingsCard.tsx:1146,1325`. The React paths follow
Lucide's 24 x 24 grid and 1.5 px stroke, so each maps to a Lucide icon. The
files in this directory are `lucide-static` SVGs, unmodified, and keep
Lucide's ISC licence (see `LICENSE`).

| React `IconName` | Lucide icon (file) | Why |
|---|---|---|
| `x` | `x.svg` | close, reject |
| `min` | `minus.svg` | title-bar minimise |
| `max` | `square.svg` | title-bar maximise (React drew a plain square) |
| `restore` | `copy.svg` | title-bar restore (two offset squares) |
| `chevron` | `chevron-down.svg` | any dropdown or fold |
| `keyboard` | `keyboard.svg` | key hints |
| `folder` | `folder.svg` | album, folder picker |
| `images` | `images.svg` | photo, library empty state |
| `plus` | `plus.svg` | import, add |
| `check` | `check.svg` | keep, done, selected |
| `drop` | `arrow-down-to-line.svg` | drop a folder, import |
| `car` | `car.svg` | vehicle subject |
| `paw` | `paw-print.svg` | animal subject |
| `person` | `user.svg` | person subject |
| `plate` | `rectangle-horizontal.svg` | number plate |
| `eye` | `eye.svg` | preview, viewer |
| `sliders` | `sliders-horizontal.svg` | details, inspector |
| `undo` | `undo-2.svg` | undo a mark |
| `hourglass` | `hourglass.svg` | queued, waiting |
| `sun` | `sun.svg` | light theme |
| `moon` | `moon.svg` | dark theme |
| `arrowUp` | `arrow-up.svg` | move up, sort ascending |
| `arrowDown` | `arrow-down.svg` | move down, sort descending |
| `diamond` | `diamond.svg` | landmark subject |
| `chevLeft` | `chevron-left.svg` | previous frame |
| `chevRight` | `chevron-right.svg` | next frame |
| `cog` | `settings.svg` | settings |
| `dots` | `ellipsis.svg` | more actions |
| `grid` | `layout-grid.svg` | grid view |
| `filmstrip` | `film.svg` | filmstrip |
| `alert` | `triangle-alert.svg` | warning |
| *(inline, `AiSettingsCard.tsx`)* | `chevron-down.svg` | the advance disclosure |

## Drawn in Slint, not taken from here

- `Stars` (`ui/controls.slint`) draws its five stars as Slint `Path`s from
  Lucide's `star` geometry, so each star can be filled or hollow on its own.
  React used the text glyph `★` instead of an SVG.
- `KeeperMark` (`frontend/src/components/Stars.tsx`) is a hand-drawn china
  pencil tick; the thumbnail lanes draw it with `Path` (keeper blue).
- `Icon` (`ui/controls.slint`) is the wrapper that tints any of these SVGs
  with `colorize`.
- `brand-mark.svg` is Conrod's own mark (`crates/conrod-app/icons/conrod-mark.svg`),
  not Lucide.
- `spinner-arc.svg` is drawn for Conrod in Lucide's conventions (24 x 24, round
  caps) to make `Spinner` turn: Lucide has no "arc only" icon.
