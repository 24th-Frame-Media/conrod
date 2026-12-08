# Installer compatibility: Tauri's NSIS bundle vs cargo-packager's

The Slint port keeps the updater and the installer that the Tauri app had. The
point of this document is the risk in `docs/plans/slint-port.md` §Risks: *"old
Tauri updater won't run the new installer"*. The old client picks the installer
from `latest.json`, downloads it, checks the minisign signature against the key
compiled into the app, and runs it as

```
Conrod-<v>-win64-setup.exe /P /UPDATE /R /ARGS <the app's own arguments>
```

(`tauri-plugin-updater` 2.14.1, `updater_parameters`). The new installer must
therefore understand `/P`, `/UPDATE`, `/R` and `/ARGS`, write the same registry
keys the old uninstaller wrote, and land in the same directory. Anything that
differs is patched in `packaging/windows/installer.nsi`, which starts from
cargo-packager's template and changes only the lines listed below.

## Sources

| Side | File |
|---|---|
| Tauri | `tauri-apps/tauri`, `crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi`, tag `tauri-v2.12.7` (the `tauri` crate in `Cargo.lock`; the template ships in the CLI, `@tauri-apps/cli` 2.12.6 in `frontend/package-lock.json` — the template is identical between those two patch releases) |
| cargo-packager | `crabnebula-dev/cargo-packager`, `crates/packager/src/package/nsis/installer.nsi`, tag `@crabnebula/packager-v0.11.8` |
| Patched copy | `packaging/windows/installer.nsi` |

The app's identity comes from `crates/conrod-app/tauri.conf.json` and is copied
verbatim into `[package.metadata.packager]`: product name `Conrod`, identifier
`com.kapsikkum.conrod`, publisher `kapsikkum`, the same icon and licence, the
same two resources, `nsis installMode currentUser`.

## What is the same without a patch

| Item | Tauri | cargo-packager |
|---|---|---|
| Uninstall registry key | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Conrod` (`SetShellVarContext current`, `SetRegView 64`) | identical (`SHCTX` + `SetContext`) |
| `Software\<publisher>\<product>` | `Software\kapsikkum\Conrod`, value `""` = `$INSTDIR`, value `Installer Language` | identical, written by both |
| Add/Remove Programs values | `DisplayName`, `DisplayIcon`, `DisplayVersion`, `Publisher`, `InstallLocation`, `UninstallString`, `NoModify`, `NoRepair`, `EstimatedSize` | identical set |
| Shortcut names | `$SMPROGRAMS\$AppStartMenuFolder\Conrod.lnk`, `$DESKTOP\Conrod.lnk` | identical, and the default start-menu folder is empty in both, so the file lands in the root of the Start menu |
| Shortcut app id | `SetLnkAppUserModelId` (nsis-tauri-utils) | `ApplicationID::Set` (ApplicationID plugin) — same shell property, so taskbar pins survive |
| `/P` passive | parsed in `.onInit`, pages skipped, auto-close | parsed in `.onInit`, pages skipped, auto-close |
| `/NS` no shortcuts | only for silent/passive; shortcuts created otherwise | identical rule |
| `/R` relaunch | only for silent/passive, at the end of install | identical rule |
| Compression, DPI awareness, per-user elevation | `RequestExecutionLevel user` for `currentUser` | same (`highest` only for `perMachine`, which we do not use) |
| WebView2 | bootstrapper/fixed-runtime section | none — the Slint window has no WebView2. Nothing to remove: the runtime is shared system-wide, and the old app never put a file for it in `$INSTDIR`. |

## What differs, and the patch

1. **Default install directory.** Tauri sets `InstallDir "placeholder\${PRODUCTNAME}"` and, in `.onInit`, swaps the placeholder for `$LOCALAPPDATA\${PRODUCTNAME}` (`currentUser`), then prefers the directory a previous install recorded in `Software\kapsikkum\Conrod`.
   cargo-packager's template has no `InstallDir` at all and only defaults `$INSTDIR` when it is still empty, so the directory page starts from NSIS's default instead.
   **Patch:** Tauri's `InstallDir` line, Tauri's placeholder comparison in `.onInit`, and the `RestorePreviousInstallLocation` call. Result: `%LOCALAPPDATA%\Conrod`, exactly where the Tauri install is.

2. **`/UPDATE`.** Tauri parses it in both `.onInit` and `un.onInit`, passes it to the previous version's uninstaller, and the uninstaller then keeps shortcuts, the autostart value and app data. cargo-packager's template has no `/UPDATE` at all — it is passed by nobody in the cargo-packager updater and simply ignored by NSIS, which is harmless for a *new* install but wrong when replacing one: without it the old uninstaller would delete the shortcuts (and offer to delete data).
   **Patch:** a `Var UpdateMode`, the flag parsed in both init functions, `/UPDATE` appended when the previous uninstaller is run, the uninstaller's shortcut removal wrapped in `${If} $UpdateMode <> 1`, and auto-close for the update case.

3. **Passive install over an existing version.** cargo-packager's `PageReinstall` ends with `Call SkipIfPassive`, so in `/P` mode the page aborts and **the previous version is never uninstalled**: the new files are copied over the old ones and anything the release dropped stays behind. Tauri calls `PageLeaveReinstall` from the passive path instead.
   **Patch:** in `PageReinstall`, a passive install runs `PageLeaveReinstall` (which now always takes the "uninstall before installing" branch when `$PassiveMode = 1`) and then skips the dialog. The previous uninstaller runs as `<uninstall.exe> /UPDATE /P _?=<install dir>`, deletes the old files (including `uninstall.exe`, which `PageLeaveReinstall` then removes from the directory), and the install section writes a fresh one. Shortcuts and data survive because of `/UPDATE`. This is also what the cargo-packager updater relies on: it passes `/P /R` and no `/UPDATE`, and the installer turns that into an update.

4. **`/ARGS` on relaunch.** Tauri's updater relaunches with the app's own command line (`/R /ARGS ...`) and its installer hands them to `nsis_tauri_utils::RunAsUser`. cargo-packager's template relaunches with no arguments.
   **Patch:** `.onInstSuccess` reads `/ARGS` and passes it to `Exec '"$INSTDIR\Conrod.exe" $ARGS'`. A per-user install needs no `RunAsUser` de-elevation.

5. **Uninstaller signing and icon.** Not patched: Tauri signs the uninstaller with `!uninstfinalize` (Authenticode) — not used here (D3: Authenticode is deferred, see the plan's decisions). The uninstaller icon is not set by cargo-packager's template (cosmetic only).

## Data and uninstall

Tauri's uninstaller offers a "delete app data" checkbox (unchecked by default) and then removes `%APPDATA%\com.kapsikkum.conrod` and `%LOCALAPPDATA%\com.kapsikkum.conrod` — WebView2's localStorage, which the Slint build no longer uses. cargo-packager only offers that checkbox when `nsis.appdata-paths` is configured; it is not, so **the Slint uninstaller never deletes user data**. The library and settings live in the data root (`~/.conrod`, or `CONROD_HOME`), which neither installer has ever touched. A machine that once ran the Tauri build may be left with `%APPDATA%\com.kapsikkum.conrod`, a WebView2 profile directory with no reader; it is safe to delete by hand and the upgrade test notes it.

## Signing and the manifest

- **Signature.** `cargo packager signer sign <file>` writes `<file>.sig` containing the base64 of a minisign signature box, exactly what `tauri signer sign` writes. Both updaters verify it against the same public key (`dW50cnVzdGVk…` in `tauri.conf.json`, copied to `PUBKEY` in `crates/conrod-ui/src/update/mod.rs`). The release workflow signs with the existing `TAURI_SIGNING_PRIVATE_KEY` / `_PASSWORD` secrets.
- **Manifest.** `scripts/latest-json.mjs` writes one platform object under both `windows-x86_64-nsis` (Tauri reads the installer suffix) and `windows-x86_64` (cargo-packager reads the plain target). Tauri ignores unknown fields, so both clients read the same file.
- **`format` is required by the new client.** `cargo-packager-updater` 0.2.3 deserialises `format` as a **mandatory** field of each platform entry (`missing field \`format\`` when absent — `crates/conrod-ui/src/update/check.rs` tests this). Old manifests therefore fail to parse in the Slint client until the next release rewrites `latest.json` / `beta.json`; Tauri clients are unaffected. `scripts/latest-json.mjs` adds `"format": "nsis"` to both entries, and `.github/workflows/check.yml` runs the script and asserts the field for both keys.

## What the package contains

| Path next to `Conrod.exe` | Where it comes from |
|---|---|
| `Conrod.exe` | `target/release/Conrod.exe` (`[[bin]]` in `crates/conrod-ui/Cargo.toml`) |
| `resources/` | `crates/conrod-app/resources` — the pinned ExifTool (and models, when bundled), filled by `scripts/fetch-release-assets.ps1`, as Tauri's `bundle.resources` did |
| `lightroom-plugin/ConrodBridge.lrplugin/` | `lightroom-plugin/ConrodBridge.lrplugin` — the same resource mapping Tauri's config had |
| `*.dll` | the Visual C++ runtime, staged out of the Visual Studio x64 redistributable by `release.yml` |
| `portable` | portable zip only: the marker that makes the updater offer a download link instead of an install |

**ONNX Runtime and DirectML.** None are bundled today and none are added. `ort` 2.0 links `onnxruntime` statically, and its Windows DirectML download contains exactly one DLL, `DirectML.dll`, which `ort-sys` copies into the cargo *build* directory (`target/release/build/`), not next to the exe. Tauri's bundler adds only `WebView2Loader.dll` (windows-gnu) and the Visual C++ runtime, so the current release ships no ONNX DLL either — `Device::Auto` falls back to the CPU when DirectML cannot load (`crates/conrod-vision/src/detect.rs`). Adding `DirectML.dll` would enable the DirectML provider (installer +18 MB); that is a separate decision, not an installer-compatibility one. The staging step in `release.yml` is the single place to add it if the Windows gate asks for it.

## Still different, deliberately

- The old install may leave `%APPDATA%\com.kapsikkum.conrod` (WebView2 profile) behind; nothing reads it and it is not removed automatically.
- A passive downgrade is not refused (Tauri aborts one when downgrades are disabled). The updater only ever offers a newer version, and a hand-run older installer is a support action, not a path to protect.
- The installer is not Authenticode-signed, exactly like today's; SmartScreen asks once.
