# Icon map: React (`frontend/src`) to Lucide

Every icon the React UI draws comes from one set: `frontend/src/components/basics.tsx`
(`PATHS`, exported as `IconName`) plus the inline chevron in
`frontend/src/screens/AiSettingsCard.tsx:1146,1325`. The React paths follow
Lucide's 24 x 24 grid and 1.5 px stroke, so each maps to a Lucide icon. Most
files in this directory are `lucide-static` SVGs, unmodified; the title-bar
window glyphs and the sun/moon are re-exported from the React paths at the React
stroke (see below). All keep Lucide's ISC licence (see `LICENSE`).

| React `IconName` | File | Why |
|---|---|---|
| `x` | `x.svg` / `win-close.svg` | close, reject; the title bar takes the 1.5 re-export |
| `min` | `win-min.svg` | title-bar minimise |
| `max` | `win-max.svg` | title-bar maximise (React drew a plain square) |
| `restore` | `win-restore.svg` | title-bar restore (two offset squares) |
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
- `brand-mark.svg` is Conrod's own mark (`crates/conrod-ui/icons/conrod-mark.svg`),
  not Lucide: that file in this crate is the canonical copy.
- `spinner-arc.svg` is drawn for Conrod in Lucide's conventions (24 x 24, round
  caps) to make `Spinner` turn: Lucide has no "arc only" icon.
- `win-min.svg`, `win-max.svg`, `win-restore.svg` and `win-close.svg` are Conrod's
  own re-exports of the React `Icon` paths (`basics.tsx:35-38`) at `stroke-width
  1.5`, because Lucide's `minus`/`square`/`copy`/`x` draw at 2 px with round caps
  and a rounded square, which the title bar's 46 px window cells showed as too
  heavy. The minus and the squares take butt caps and miter joins for the sharp
  corners the title bar shows; the X keeps React's round caps, without which its
  45° strokes read 8 px instead of React's 10. `x.svg` keeps serving the
  sheets' close buttons; `minus.svg`, `square.svg` and `copy.svg` are retained
  as the Lucide originals (nothing else draws them).
- `sun.svg` and `moon.svg` are re-exported the same way from the React paths
  (`basics.tsx:54-55`) at 1.5; Lucide's own files drew the 2 px stroke.
