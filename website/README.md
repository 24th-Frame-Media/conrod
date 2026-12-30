# Conrod website

Static showcase site for [Conrod](https://github.com/24th-Frame-Media/conrod), a native Linux and Windows app for motorsport photographers. No build step and no analytics. The only script picks the visitor's platform in the download section. Fonts and icons are self-hosted.

## Dynamic version and CI

The version and release date on the page are not edited by hand.
`scripts/update-version.py` finds the highest version among the
[releases](https://github.com/24th-Frame-Media/conrod/releases), betas included,
and rewrites every `[data-version]`, `[data-release-date]` and
`[data-release-url]` element in the HTML. Links with `data-asset` go straight to
the file whose name ends that way, and the `[data-beta]` note shows only while
that version is a beta. If the fetch fails, the defaults already in the HTML are
kept.

- `.github/workflows/website.yml` **check job** (push/PR): syntax-checks the
  JS, builds a copy with the version injected, and smoke
  tests it over a local server.
- **update-version job** (daily schedule + manual dispatch): injects
  the latest version into `index.html` and commits the bump as
  `github-actions[bot]` when it changed.
- **deploy job** (push, daily schedule, manual): builds a copy with
  the version injected and deploys it to **GitHub Pages** via Actions
  artifacts. It also runs when a release is published. The daily
  scheduled run redeploys even when the version bot's commit does not
  trigger a workflow, so the live page always shows the latest release.

Run it locally any time:

```sh
python3 scripts/update-version.py            # refresh index.html in place
python3 scripts/update-version.py --out _site  # build a copy instead
```

## Guide and reference pages

`scripts/build-guide.py` turns the Markdown in `docs/guide/`, `docs/wiki/`
and `docs/user/ai-models.md` into pages under `guide/` in the built copy.
The order, the menu titles and the addresses live in `guide-nav.json`.
The guide start page at `guide/` is made from that list, one line per page
from its first sentence. Links between pages become clean relative
addresses, links to other repo files go to GitHub, and pictures in use
are copied with their size set. A page listed in `guide-nav.json` that
does not exist, or a broken link or anchor, fails the build. The pages
work without JavaScript, apart from search: the search index is built at
build time and fetched only when a search box is used.

Build and run locally:

```sh
pip install markdown==3.11.5   # the same pinned version CI installs, with hashes
python3 scripts/update-version.py --out _site
python3 scripts/build-guide.py --out _site
python3 -m http.server 4173 --directory _site
# open http://localhost:4173/guide/
```

While `docs/guide/` is still being written, add `--allow-missing` to the
guide build to skip pages that do not exist yet.

## Run locally

```sh
python3 -m http.server 4173
# open http://localhost:4173/
```

## Files

- `index.html`: the whole page
- `style.css`: all styling for the front page
- `guide.css`, `guide-search.js`, `guide-nav.json`: the guide pages, their search, and their menu and order
- `scripts/build-guide.py`: builds the guide and reference pages from the Markdown in `docs/`
- `assets/img/`: screenshots and race photos, see Pictures
- `assets/icons/`: Conrod mark + app icon (from the app repo)
- `assets/fonts/`: Noto Sans + Cascadia Mono (SIL OFL 1.1, licences included), matching the app's `Theme` fonts in `crates/conrod-ui/ui/theme.slint`

## Pictures

Every picture shows the real app screens, a real race photo, or a credited Wikimedia Commons photo, saved as WebP in `assets/img/`. `setup.webp`, `import.webp`, `entry-list.webp` and `export.webp` show the real app with a new library and copies of race photos from the Bathurst 1000. Conrod read the cars itself. Two makes were wrong and I corrected them in the app before the export picture.

| File | Where | What |
| --- | --- | --- |
| `review.webp`, `review-small.webp` | Hero, and its crop for phones | Review, the grid |
| `pan.webp` | Culling | A panned photo; the box in `style.css` (`.bracket`) is where Conrod found the car |
| `scan.webp` | Inside the app | The Scan screen |
| `library.webp` | Inside the app | The Library |
| `loupe.webp` | Review | One photo in the loupe, with boxes on |
| `number.webp` | Identify | The words beside it are what Conrod read in this photo |
| `moment.webp` | Custom AI | The same, for Spotter and Decider |
| `car-meet.webp` | Guide: car meets | "Car meet Singapore" by Iorisrandombses5001, Wikimedia Commons, CC0 |
| `dealership.webp` | Guide: dealership stock | "Münster, Beresa, Mercedes-Benz C-Klasse Cabrio -- 2018 -- 1708" by Dietmar Rabich, Wikimedia Commons, CC BY-SA 4.0 |
| `setup.webp` | Guide: getting started | The setup wizard asking what you shoot. The library behind it is new and empty. |
| `import.webp` | Guide: first race day | The Import photos sheet with a folder of photos picked. |
| `entry-list.webp` | Guide: race weekend | The Import photos sheet with Advanced open and the Entry list button. Same photos as `import.webp`. |
| `export.webp` | Guide: hand over | The Export sheet listing stars, colour labels and keywords. Open over Review, after a real scan. |

To replace one, keep the file name, and update `width`, `height` and `alt` in
`index.html` if the picture changes.

## Taking new pictures

Take them in the real app, not with the demo library (`--mock`).

- Use a new library, so no private album names show.
- Use copies of the photos in a folder with a plain name, so no private path shows.
- Only use photos that may be public, without recognisable people. Never add the raw files to this repository.

## Notes

- Linux and Windows are equal. List only the packages attached to the latest release.
- Copy must stay factual: no invented testimonials, user counts, or benchmarks beyond what the app repo publishes.
