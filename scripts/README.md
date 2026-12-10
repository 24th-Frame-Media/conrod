# Release scripts

| script | who runs it | what it does |
| --- | --- | --- |
| `stage-assets.ps1` | maintainer, once per asset change | gathers the exact model files and ExifTool the port was tested with, writes `assets.json` (pinned SHA-256 + licence per asset), fills `crates/conrod-ui/resources/` for a local build, and leaves `dist/assets-v1/*` to publish as a GitHub release named `assets-v1` |
| `fetch-release-assets.ps1` | CI | downloads the assets from that release into `resources/` and refuses any whose hash differs from `assets.json` |
| `check-version.py` | CI and developers | fails unless every crate and (in CI) the tag agree on the workspace version |
| `release.py` / `release-notes.py` / `release-notes-lib.py` / `latest-json.py` | maintainer and CI | version bumps, CHANGELOG/whats-new generation and the updater manifest; python3, no Node |
| `i18n.mjs` (deleted) | — | the old frontend catalogue extractor: the Slint UI marks strings with `@tr(...)` at compile time and the engine catalogue is Rust (`conrod-view::i18n`), so there is nothing to extract or check with a script |

The app resolves models in `~/.conrod/models` first, then `resources/models` beside the executable
(`conrod_core::models`), so a developer checkout does not need any of this.
