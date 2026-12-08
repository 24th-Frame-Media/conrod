# L53-wizard-lr · Setup wizard, Lightroom bridge, About

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Setup wizard | `frontend/src/components/SetupWizard.tsx` | 1-436 (save 125-168, keys 175-189, steps 215-423) |
| Wizard model | `frontend/src/lib/wizard.mjs` | 1-305 |
| Lightroom plug-in card | `frontend/src/components/LightroomBridge.tsx` | 1-91 |
| Lightroom words | `frontend/src/lib/lightroom.mjs` | 1-96 |
| Plug-in status words | `frontend/src/lib/lightroomPlugin.mjs` | 1-33 |
| About tab content (update, language, setup, library, overrides) | `frontend/src/screens/Settings.tsx` | 54-221 |
| Model size/facts used by wizard | `frontend/src/lib/modelSize.mjs`, `frontend/src/lib/aiCard.mjs` | `vramWords`, `needsLine` |
| Strictness | `frontend/src/components/StrictnessSlider.tsx` | 1-28 |
| CSS | `frontend/src/styles/screens.css` | 2747-2793 (wizard), 2195-2206 (Lightroom) |
| CSS | `frontend/src/styles/base.css` | 178 |

## 2. Element inventory (visual order)

**Wizard** (`SetupWizard.tsx:195-434`), a modal overlay `role=dialog aria-modal`:
1. Close X (`Skip setup`, title `Skip setup (Esc)`).
2. Head: `Step {n} of 5`; on step 0 a `Language` select.
3. Dot strip (5 dots: on/done).
4. **Step 1 · What you shoot** (`:215-242`): title/lede `Pick everything you shoot…`; chip groups per category (checkbox chips with hints); `New imports start as` select when >1, or `New imports will start as {type}.`
5. **Step 2 · People and reading** (`:244-279`): per shoot type `At {type}, who is in your pictures?` radios (people answers); `What should Conrod read?` checkboxes (read keys, disabled with `Nothing you shoot can use this` / `For {types}`).
6. **Step 3 · How picky** (`:281-309`): `Blur check` radios `Match each shoot type` / `Always the same level` (+ `StrictnessSlider`); `Moments` checkbox `Let moments help choose keepers` + long hint.
7. **Step 4 · This computer** (`:311-391`): GPU line (`{used} video memory, {free} free` or `No graphics card found`); `Model size` radios (ready/off, recommended tag); warnings when models do not fit; `Use/Download the built-in reader` checkbox + needs line; `Use/Download the moment judge` checkbox + needs line; `Finish and open Settings` link.
8. **Step 5 · All set** (`:393-423`): summary list (title, `new imports` tag, looks/reads/moments/blur sentence) or the usual-choices lede; download notes.
9. Footer (`:425-431`): `Back`, primary `Next` (`Skip this step` when nothing selected on step 0) and on the last step `Save and finish` / `Finish` / `Saving…`.

Keys (`:175-189`): `Enter` advances (not from button/select/a/textarea), `Esc` skips the whole setup; first control focused per step (`:119-123`).

**Lightroom bridge** (`LightroomBridge.tsx:66-90`): section `Lightroom Plug-in`, hint `Optional. Adds live flags… restart Lightroom after installing…`; row `Lightroom Classic plug-in` with status line, button `Install plug-in` / `Remove plug-in` / `Working…`; bundle note; remove asks `window.confirm('Remove the Conrod Bridge from Lightroom Classic? …')`.

**About** (`Settings.tsx:54-221`): `App updates` section (version, check button, update badge, ready row with highlights, `Install update and restart`, error row, `Release notes` with `What's new` + `Releases`); `Language` select; `Set up Conrod` → `Set up Conrod again`; `This library` (Albums, Photos, Known vehicles + open); `Album overrides` list.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Next / Back | step state | `SetupWizard.tsx:170-172` |
| Enter / Esc | next / skip | `:175-189` |
| Finish | `call('save_settings', {user_profile, scan_profile?, vlm_services?, use_decider?, model_size?})`; optional `installModels(ids)` / `installDecider()`; `onSaved(saved)`; close | `:125-168` |
| Open Settings from step 4 | save then `onOpenSettings` | `:388` |
| Install plug-in | `call('install_lightroom_plugin')`, `onChange(true)`, toast, refresh | `LightroomBridge.tsx:34-44` |
| Remove plug-in | confirm → `call('remove_lightroom_plugin')`, toast | `:46-59` |
| Plug-in status | `call('lightroom_plugin_status')` | `:21-32` |
| Check updates / install | Tauri updater (L61 replaces) | `Settings.tsx:277-322` |
| Language | `setLocale` | `:160` |
| Open known | catalog view (L50) | `:589` |

conrod-view: `wizard.rs` (`wizard_step_name`, `wizard_screen_title`, `wizard_language_options`,
`choice_title`, `profile_of`, `prefilled_reads`, `reader_applies`, `build_profile`,
`answers_from_profile`, `order_selected`, `summary_lines`, `list_words`, `should_auto_open_wizard`),
`lightroom.rs` (`lightroom_export_line`, `lightroom_import_line`, `pending_packages`,
`pending_line`, `lightroom_error`), `lightroom_plugin.rs` (`plugin_status_line`,
`plugin_bundle_line`), `ai_card.rs` (`needs_line`, `vram_words`, `local_model_needs`).

## 4. Navigation

Wizard: auto-opens once at startup when the profile is not done, there are no albums and What's New
was never seen (`wizard.mjs:158-161`), or from Library `Set up Conrod` / Settings `Set up Conrod
again` / `?wizard=1`. Closes to Library or Settings. Lightroom card: Settings → Lightroom tab.
About: Settings → About tab. Crumbs for Settings: `Library › Settings`. Wizard is a modal
overlay, not a page.

## 5. Baseline PNGs

`target/slint/baseline/react/wizard-dark.png` / `-light.png`,
`settings-lightroom-dark.png` / `-light.png`, `settings-about-dark.png` / `-light.png`,
`lightroom-import-*.png` (the import sheet is L44/L46, not this lane).

## 6. Lane split advice

Likely >600 Slint lines (five wizard steps + Lightroom + About). Split:

- **L53a — Setup wizard**: `ui/panel/wizard.slint` (dots, five step bodies, footer), controller
  `src/screens/wizard.rs` (step state, summary, save).
- **L53b — Lightroom bridge + About**: `ui/panel/lightroom.slint`, `ui/panel/about.slint`
  (update card, language, library, overrides); `src/screens/lightroom.rs`; `src/screens/about.rs`.

Boundary: `wizard.slint` is the modal; `lightroom.slint` and `about.slint` are Settings tab bodies.

## 7. Dependencies and gaps

Depends on: L51 (Settings frame/host for Lightroom and About), L52 (model facts/size wording in
wizard step 4), L61 (updater UI replaces the Tauri update card), L12 kit (`Sheet`, `Select`,
`Radio`, `Checkbox`, `Slider`), L24 (`wizard.rs`, `lightroom.rs`, `lightroom_plugin.rs`).

Gaps:
- `api.rs` lacks `lightroom_plugin_status`, `install_lightroom_plugin`,
  `remove_lightroom_plugin`, `import_known`; `save_settings` and `install_models` exist.
- About's update card is Tauri-only (`@tauri-apps/plugin-updater`, `plugin-process`,
  `plugin-opener`); L61 must supply `update/check.rs` + install.
- `window.confirm` in the Lightroom remove path has no Slint equivalent (needs `ConfirmSheet`).
- About is listed in both L51 and L53 briefs; decide one owner (recommended: L53 owns the content,
  L51 owns the tab frame).
- `lightroom.mjs` also powers the Lightroom import sheet (L44/L46), so the module is shared.
