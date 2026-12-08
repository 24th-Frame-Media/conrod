# L51-settings · Settings page frame, general fields, Display section, Maintenance

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
Plan maps Settings to a greycard-style sheet (`slint-port.md:158-161,177`); `slint-nav-parity.md` §6
item 23 records that React has it as a full page with its own 240 px nav and save bar.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Settings page | `frontend/src/screens/Settings.tsx` | 1-613 (update section 54-131, about 133-221, page 246-613) |
| Rows / sections | `frontend/src/components/SettingsFields.tsx` | `Segmented` 20-61, `SettingsRow` 76-88, `SettingRow` 102-212, `SettingsSection` 225-273 |
| Maintenance | `frontend/src/components/Maintenance.tsx` | 1-142 |
| Settings catalogue | `frontend/src/lib/settings.mjs` | `NAV`/`SECTIONS`/`FIELDS` (486 lines; nav 26-33) |
| Updates view | `frontend/src/lib/updates.mjs` | `updatesView` (addendum → L51) |
| Hosts | `frontend/src/screens/Settings.tsx` | AI card 514-543, Lightroom 545-556, maintenance 558-566, about 568-592, advanced 594-604 |
| CSS | `frontend/src/styles/screens.css` | 1424-1746, 2570-2622 |
| CSS | `frontend/src/styles/base.css` | 663-668 |

## 2. Element inventory (visual order)

1. **Dev banner** (dev only, `Settings.tsx:417-423`): `DEV`, `Development instance: … {home} …`, `Open data folder`.
2. **Body** (`:424-609`):
   - **Nav** 240 px (`:425-464`): search `Find a setting…` (`aria-label="Find a setting"`, Esc clears) + clear X; vertical `role=tablist` `aria-label="Settings sections"` of 8 tabs (Culling, New imports, AI models, Files and metadata, Lightroom, Maintenance, About Conrod, Advanced) with dirty dot + sr-only count, `aria-selected`, roving tabindex. Keys `↑`/`↓` wrap, `Home`/`End` (`:370-382`).
   - **Content** (`:466-608`): `h2` = active nav label (or `Settings` while searching) + lede `Defaults for new imports. Albums keep their own choices.` (not for About/Maintenance). Search results: header `{n} settings matching “query”`, `Clear search`, empty hint `Try “burst”, “plate”, “strictness” or “tray”.`, grouped rows.
   - Sections for Culling / New imports / Files: `SettingsSection` cards with rows (label, hint, control).
   - Photo reading: settings sections; `ai-models` section is the AI card (L52); `Model benchmark` fold (L50).
   - Lightroom: `LightroomBridge` card (L53) + rows.
   - Maintenance: `Maintenance` (below).
   - About: update section (`App updates`, version row, `Check for updates`, badge `Checking…`/`Update available`/`Up to date`/`Could not check`, ready row with release notes fold, `Install update and restart` / `Downloading {n}%…`, error row, `Release notes` row with `What's new` + `Releases`), then Language, Set up Conrod (`Set up Conrod again`), This library (Albums, Photos, Known vehicles + `Open known vehicles`), Album overrides.
   - Advanced: `WorkflowSettings` (parallel switch, hardware note, stage order presets/list/preview) + `DeveloperModels`.
3. **Save bar** (`:384-396`): dirty dot + `{n} unsaved changes in {tabs}` or `All changes saved`, `Discard`, `Save changes`.

**Maintenance** (`Maintenance.tsx:52-141`): `Setup` row (`Check setup`, `Install what is missing`) + health list (dot, name, detail / `Ready` / `Not downloaded`); `Cache and storage` row (cache hint `{files} cached files · {size} MB · …`, `Refresh usage`, `Clear unused cache`, `Clear previews`); `Reset library data` danger row (`Reset library…`); confirm sheets `Clear cached files?` / `Reset the library?` with `Clear cache` / `Reset everything`.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Tab click / arrows | `pickTab`; clears search | `Settings.tsx:365-382` |
| Search | `searchFields(query)` over `FIELDS` | `:331-338` |
| Field edit | `setValue(key, value)` in the draft | `:343-345` |
| Save | `engine.saveSettings(draft)` → `api.rs::save_settings`; toast `Settings saved.`; `onModelsChanged` | `:357-361` |
| Discard | draft = saved | `:363` |
| Check updates | Tauri `check()`; badge, toast when forced | `:277-302` |
| Install update | `update.downloadAndInstall` + `relaunch` | `:304-322` (L61 replaces with cargo-packager-updater) |
| Check setup | `call('health')` | `Maintenance.tsx:62` |
| Install missing | `call('install_models')` then health | `:68` |
| Refresh usage | `call('cache_info')` | `:95`, `:24` |
| Clear unused / previews | confirm → `call('cache_clear', {orphaned|previews:true})` | `:38-50`, `:128-129` |
| Reset library | confirm → `call('reset_all')` | `:122-126` |
| Open known | catalog view with `Known` | `Settings.tsx:398-413` |
| Language | `setLocale` | `:160` |

conrod-view: `settings.rs` (`visible_tabs`, `resolve_nav`, `nav_of_section`, `dirty_keys`,
`dirty_tabs`, `dirty_nav`, `fields_of`, `search_fields`, `album_override_counts`,
`normalize_identify_order`, `move_identify_stage`), `apply.rs`, `theme.rs`, `dev_info.rs`,
`health.rs`, `engine_text.rs`. No `updates.rs` module.

## 4. Navigation

Settings is a main page (`page === 'Settings'`, `App.tsx:572-575`), opened from the sidebar footer
`Settings`, the wizard's `Open settings`, or a vision-off card (`openTab` nonce). Crumb:
`Library › Settings` (`App.tsx:470-471`). Leaving: any other page. Sidebar stays; right pane none.
Focus: nav tablist, then content; keys per §3 above.

## 5. Baseline PNGs

`target/slint/baseline/react/settings-culling-*.png`, `settings-new-imports-*.png`,
`settings-photo-reading-*.png`, `settings-files-*.png`, `settings-lightroom-*.png`,
`settings-maintenance-*.png`, `settings-about-*.png`, `settings-advanced-*.png`,
`menu-open-*.png`.

## 6. Lane split advice

Definitely >600 Slint lines. Split:

- **L51a — frame, nav, search, field rows, save bar**: `ui/panel/settings/settings-page.slint`
  (dev banner, nav, search, section/row components, save bar), `src/screens/settings.rs`
  (draft, dirty, save, tab keys).
- **L51b — Maintenance + About/updates + Advanced hosts**: `ui/panel/settings/maintenance.slint`,
  `ui/panel/settings/about.slint` (update card, language, library, overrides), the Advanced hosts;
  `src/screens/settings_extra.rs`. L53 owns the About content it also lists; see L53 §7.

Boundary: L51a owns the page chrome and generic rows; L51b owns the three non-generic tab bodies.

## 7. Dependencies and gaps

Depends on: L34 (shell), L12 kit (`Section`, `Segmented`, `Select`, `TextField`, `Switch`,
`Toggle`, `Sheet`, `ConfirmSheet`, `ProgressBar`), L24 (`settings.rs`), L52 (AI card), L53
(wizard/Lightroom/About overlap), L50 (Known/Benchmark hosts), L61 (updater UI).

Gaps:
- `updates.mjs` has no `conrod-view` module (`updatesView`).
- `api.rs` lacks `cache_info`, `cache_clear`, `cover`; `health`, `install_models`, `reset_all` exist.
- Tauri-only pieces (`getVersion`, `openPath`, `openUrl`, `check`, `relaunch`) need Slint/L61/Rust
  replacements.
- Display section (theme, colour-manage previews, scrollbar size, cell size) is **new** in the plan
  (`slint-port.md:597-599`), with no React source.
- Overlapping ownership with L53 for the About tab and with L52 for the AI tab must be resolved.
