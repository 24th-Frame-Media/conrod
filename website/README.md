# Conrod website

Static showcase site for [Conrod](https://github.com/24th-Frame-Media/conrod), a native Linux and Windows app for motorsport photographers. No build step, no JavaScript, no analytics. Fonts and icons are self-hosted.

## Dynamic version and CI

The version and release date on the page are not edited by hand.
`scripts/update-version.py` fetches the latest release of
[24th-Frame-Media/conrod](https://github.com/24th-Frame-Media/conrod/releases)
and rewrites every `[data-version]`, `[data-release-date]` and
`[data-release-url]` element in the HTML. If the fetch fails, the
defaults already in the HTML are kept.

- `.github/workflows/ci.yml` **check job** (push/PR): syntax-checks the
  JS, builds a copy into `_site/` with the version injected, and smoke
  tests it over a local server.
- **update-version job** (daily schedule + manual dispatch): injects
  the latest version into `index.html` and commits the bump as
  `github-actions[bot]` when it changed.
- **deploy job** (push, daily schedule, manual): builds `_site/` with
  the version injected and deploys it to **GitHub Pages** via Actions
  artifacts (`configure-pages` enables Pages on first run). The daily
  scheduled run redeploys even when the version bot's commit does not
  trigger a workflow, so the live page always shows the latest release.

Run it locally any time:

```sh
python3 scripts/update-version.py            # refresh index.html in place
python3 scripts/update-version.py --out _site  # build a copy instead
```

## Run locally

```sh
python3 -m http.server 4173
# open http://localhost:4173/
```

## Files

- `index.html`: the whole page
- `style.css`: all styling
- `assets/icons/`: Conrod mark + app icon (from the app repo)
- `assets/fonts/`: Noto Sans + Cascadia Mono (SIL OFL 1.1, licences included), matching the app's `Theme` fonts in `crates/conrod-ui/ui/theme.slint`

## Screenshots: placeholders for now

The app is mid-redesign, so every screenshot slot is a designed placeholder. There are three:

| Slot | `data-slot` | Final screen |
| --- | --- | --- |
| Hero | `review` | Review / cull grid |
| Inside the app | `scan` | Scan / Ingest live page |
| Inside the app | `library` | Library / album queue |

To swap in a real screenshot, replace the placeholder markup inside the matching `<figure class="shot" data-slot="…">` with an image, keeping the figure and caption:

```html
<figure class="shot" data-slot="review">
  <img src="assets/img/review.png" width="1600" height="1000" alt="Conrod Review: the cull grid with keepers and race numbers.">
  <figcaption>Review · the cull grid</figcaption>
</figure>
```

Save finals under `assets/img/` (e.g. `review.png`, `scan.png`, `library.png`). No other changes needed. There is no lightbox script to wire up.

## Notes

- Linux is first-class: the download section leads with Linux (Flatpak, tarballs, Arch, Nix) alongside Windows.
- Copy must stay factual: no invented testimonials, user counts, or benchmarks beyond what the app repo publishes.
