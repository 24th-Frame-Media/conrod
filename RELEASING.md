# Releasing the native Conrod

The native app replaced the Python app on 20 Sept 2026; the Python code (up to v0.8.0) is on the
`legacy-python` branch. Releases are plain `v*` tags built by `.github/workflows/release.yml`; a tag with a suffix
(`v1.0.0-beta.1`) is published as a pre-release, which GitHub does not treat as "latest". The in-app updater only
reads the `latest.json` / `beta.json` manifests (see below), so the old Python zips are never offered.

## What a release contains

| file | what |
| --- | --- |
| `Conrod-<v>-win64-setup.exe` | NSIS installer, per-user (no admin), Visual C++ runtime bundled (no WebView2) |
| `Conrod-<v>-win64.zip` | portable: `Conrod/Conrod.exe`, `Conrod/resources/{models,exiftool}` |
| `SHA256SUMS.txt` | `sha256sum` format, both files |

The app looks for models in `~/.conrod/models` first, then `resources/models` beside the exe
(`conrod_core::models`), and for ExifTool in `resources/exiftool`, then `PATH`.
Missing models and ExifTool are installed at run time from the SHA-256-pinned manifest. Ollama and its vision model are configured separately.

## The pinned assets (published 20 Sept 2026 as `assets-v1`)

Models and ExifTool are pinned by SHA-256 in `scripts/assets.json`; CI refuses anything else. `assets-v1` is
published (8 files, each re-downloaded from its public URL and checked against the manifest; a first run on an empty
library installed the missing models from it). To publish a new set:

```powershell
powershell -File scripts/stage-assets.ps1        # collects the tested files, rewrites assets.json
gh release create assets-v2 dist/assets-v2/* --title "Conrod assets v2" --notes-file notes.md `
  --prerelease --latest=false
git add scripts/assets.json && git commit -m "Pin release assets"
```

**Always `--prerelease --latest=false`.** The Python app's updater reads GitHub's *latest* release; an assets release
that became "latest" would be offered to every Python install as an update. Repeat (editing `release` in the script)
only when a model or ExifTool changes.
Licences are recorded per asset in `assets.json`; ExifTool's own licence files ship inside
`resources/exiftool/exiftool_files`.

## Cut a beta

1. Bump the version: `Cargo.toml`'s `[workspace.package] version` is the single source of truth (every
   crate inherits it). Run `python3 scripts/release.py --beta` (or
   `--patch`/`--minor`/`--major`/`--set X.Y.Z`, add `--tag` to commit and tag) rather than editing it by hand.
   `python3 scripts/check-version.py` must pass; CI runs it too. The native line continues above the Python
   app's 0.8.x, so the betas are `1.0.0-beta.N` and the first stable release is `1.0.0`.
   With `--tag`, it also regenerates `CHANGELOG.md` and `crates/conrod-ui/data/whats-new.json` for the version
   just set (see below) and includes them in the release commit.
2. On `main`, `git tag v1.0.0-beta.1 && git push origin v1.0.0-beta.1`.
3. `.github/workflows/release.yml` first runs its `test` job — `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings` and
   `cargo test --release --workspace` — and the build jobs only start once it passes. The Windows job then
   fetches the pinned assets, generates the release notes (below), builds the app and the installer with
   cargo-packager, assembles and signs the portable folder and installer, checksums them and publishes
   the release (a pre-release when the version has a suffix). The Linux job builds the Flatpak and
   tarball and **self-tests the shipped bundle** (`conrod-cli selftest` inside the Flatpak sandbox:
   models found and loaded, a frame through detector + sharpness + OCR, ExifTool, database). A failing
   test or self-test fails the release. There is no Node anywhere in the release flow: the scripts are
   python3.
   A manual `workflow_dispatch` run on `main` runs the same tests and build and uploads the files as a
   workflow artifact; it never publishes a release or touches the update manifests. Only a `v*` tag publishes.
4. Check by hand on a clean profile: install, scan a folder, review, identify, write XMP on a copy.

## Release notes and "What's new"

One generator, `scripts/release-notes.py`, drives three things from the same git history: the GitHub
release body, `CHANGELOG.md`, and the in-app "What's new" sheet (Settings → **What's new**, and once by
itself the first time a new version is opened). Only user-facing commits count: `feat` → New, `perf` and
`security` → Improved, `fix` → Fixed; `chore`, `ci`, `test`, `docs`, `refactor`, dev-only scopes
(`scripts`, `ci`, `deps`, ...) and merge commits are dropped automatically, as is wording that reads as
developer-only ("refactored", "lint", "CI", ...).

A commit steers its own line with a `Release-note:` trailer in the body (`Release-note: Cull with the
camera's focus point.`, or `Release-note: skip` to leave it out). A commit already made is steered instead
from `scripts/release-notes.overrides.json`, keyed by a commit hash (7+ hex characters): a string replaces
the wording, `"skip"` drops it, `{ "section": "New", "text": "..." }` can also move it between New,
Improved and Fixed, and an array gives several notes for one commit. The same file's `"versions"` map
gives each release its one-line `highlights` (and can `add` notes with no commit of their own, or override
a tag's date). **Write for the photographer using Conrod, not the code**: say what changed in their
workflow, never how it was implemented.

```
python3 scripts/release-notes.py --audit [--from <ref>]   # commits that still need wording in overrides.json
python3 scripts/release-notes.py --unreleased             # last tag -> HEAD, as Markdown
python3 scripts/release-notes.py --version 1.0.0-beta.9   # one release's notes (range ends at its tag, or HEAD)
python3 scripts/release-notes.py --all --write            # CHANGELOG.md + crates/conrod-ui/data/whats-new.json
```

Before tagging, run `--audit` and add any new commits to the overrides file. `scripts/release.py --tag`
runs `--all --write --release <version>` for you and includes the regenerated files in the release commit,
so CHANGELOG.md and the in-app sheet are correct as soon as the tag is pushed. `release.yml` runs
`--version <tag>` itself (the checkout fetches full history so it can walk the tag range) and uses the
Markdown as the GitHub release body, with the install instructions appended after it; the same text goes
into `latest.json`'s `notes` field for the updater's "Release highlights".

Locally: `stage-assets.ps1`, `cargo build --release -p conrod-ui`, copy `target/release/Conrod.exe`
next to `crates/conrod-ui/resources`, and run the engine self-test with
`cargo run --release -p conrod-cli -- selftest`. Producing the installer locally needs cargo-packager
(`cargo install cargo-packager` once) plus NSIS.

## Upgrading Python installs

The Python app's updater reads GitHub's latest release (never a pre-release), offers the first `.zip` asset whose
name contains `win`, checks it against `SHA256SUMS.txt`, and swaps its `Conrod` folder for the archive's `Conrod/`
folder (keeping the old one as `Conrod-previous` and rolling back if the move fails), then reopens `Conrod.exe`.
The portable zip has exactly that layout, so a **stable** release moves existing Python installs onto the native
app, and `~/.conrod` (database, settings) carries over. It needs:

- a tag starting with `v` whose number is above the Python line (`v1.0.0`; the updater compares numbers only), not
  marked pre-release;
- assets `Conrod-<v>-win64.zip` (with `Conrod/Conrod.exe` inside), `Conrod-<v>-win64-setup.exe` and a
  `SHA256SUMS.txt` covering both (Python installs without a check when the file is missing; never ship without it).

`release.yml` publishes `v1.0.0` (no suffix) as a normal release, so it becomes GitHub's latest and reaches every
Python install. Betas (`v1.0.0-beta.N`) stay pre-releases and are invisible to them. The frozen Python updater
cannot be pointed at a test server, so the first stable release is the real test of that path; the Python swap keeps
the old build as `Conrod-previous` if it fails.

## Rollback

Delete the pre-release and its tag, then put the previous version's manifest back on the `updater` release (re-run
that version's release workflow, or upload its `latest.json` / `beta.json` by hand), or installs keep being offered
the deleted build. Python users were never offered it. A user who installed the beta
keeps their `~/.conrod` untouched apart from additive tables (`native_labels`, `native_label_undo`) that
the Python app ignores, so switching back is safe.

## What only the owner can supply

- **No Authenticode code signing, by decision (20 Sept 2026).** The installer is not signed for Windows, so
  SmartScreen asks users to confirm; the release notes say so. Do not add Authenticode steps.
- **Updater signing is separate and required.** The in-app updater installs only an installer whose minisign
  signature matches the public key compiled into the app (`PUBKEY` in `crates/conrod-ui/src/update/mod.rs`,
  carried over from the old app's configuration so old installs accept new installers). The private
  key and its password are the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; without them the build produces no `.sig` and the release fails.
  Losing the key means installed copies can no longer update.
- The go-ahead for each tag.

## The in-app updater

The app uses cargo-packager's updater (`crates/conrod-ui/src/update/`). It reads a signed manifest,
downloads the installer, checks its signature and installs it in place. Two manifests live on one
release, tagged `updater`
(`.../releases/download/updater/<file>`), overwritten by every tagged release:

| file | written by | read by |
| --- | --- | --- |
| `latest.json` | stable releases (`v1.0.0`) | the stable channel |
| `beta.json` | every release, stable or pre-release | the beta channel |

Which manifest a build follows is a setting, not a compile-time choice: the update channel preference
(`update_channel`, stable by default) picks between the two endpoint constants in
`crates/conrod-ui/src/update/mod.rs`. A beta-channel user therefore moves to the stable build when it
ships, and a stable-channel install never sees a pre-release.

Old Tauri builds only ever knew `latest.json`. So that they keep updating, a pre-release also refreshes
`latest.json` while that file is missing or still names a pre-release (no stable release exists yet).
Once a stable version is in `latest.json`, pre-releases leave it alone, and the older betas receive
that stable build as their next update.

If the `updater` release is ever deleted, the next tagged release recreates it. To repair a manifest by hand,
upload a correct `latest.json` or `beta.json` (`python3 scripts/latest-json.py <version> <installer.sig> <installer-url>
<out.json> [notes]`) to that release.

## Local build

```powershell
cargo build -p conrod-ui --release
cargo packager --release -f nsis   # needs cargo-packager installed once, and NSIS
```

Output: `target/release/Conrod_<version>_x64-setup.exe`. The release executable is
`target/release/Conrod.exe`. There is no frontend build step and no Node.

Settings → Maintenance provides setup checks, missing-model installation and update checking.
The updater installs a signed installer in place; portable builds remain manual downloads.

## QA and Verification

### Installer Testing on Windows
- When testing silent installation (`/S /D=<dir>`), pass **long paths** to `/D=`. An 8.3 short path (such as `KAPSIK~1`) can cause uninstaller shortcut comparisons to fail and leave orphaned Start Menu shortcuts.
- The NSIS uninstaller preserves `HKCU\Software\kapsikkum\Conrod` (the remembered install folder) unless the "delete app data" box is ticked. Clear that registry entry if testing temporary installation paths.

### Testing the In-App Updater Locally
- The updater reads the manifest at the endpoint compiled into the build (the constants in
  `crates/conrod-ui/src/update/mod.rs`), so test with a throwaway build whose endpoint you control:
  point the stable constant at a local HTTP server (`http://127.0.0.1:<port>/latest.json`), build, and
  serve a `latest.json` with a higher `version`, the installer URL, and the installer's real `.sig`
  text, made by `python3 scripts/latest-json.py <version> <installer.sig> <installer-url> <out.json>`.
  Sign the test installer with the same private key; a signature that does not match the compiled
  public key is refused. Do not commit the endpoint change.
- Install the older build, open Settings, and run **Check for updates**.

### Isolated QA runs
- Launch the release executable with an isolated data home; `--mock` opens the built-in demo library
  instead of the real one:
  ```powershell
  $env:CONROD_HOME = "$env:TEMP\conrod-qa"
  .\Conrod.exe --mock --page library --snapshot qa.png
  ```
- `conrod-cli selftest` exercises the engine headlessly (models, detector, sharpness, OCR, ExifTool,
  database) and prints a report.

