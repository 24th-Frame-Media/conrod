# L52-ai-settings · AI settings card

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| AI settings card | `frontend/src/screens/AiSettingsCard.tsx` | 1-1372 (plain cards 1224-1318, advanced 1321-1363, helper rows 1117-1176, built-in rows 736-805, reader packs 821-903, service cards 926-974, add tile 976-997) |
| Card logic / service defs / helpers | `frontend/src/lib/aiCard.mjs` | 1-1075 |
| Vision reasons and album choice | `frontend/src/lib/vision.mjs` | 1-90 |
| VLM model label | `frontend/src/lib/vlm.ts` | 1-33 |
| Two-local-model seats | `frontend/src/components/IdentifyConcurrency.tsx` | 1-68 |
| Model size choice | `frontend/src/components/ModelSizeChoice.tsx` | via `lib/modelSize.mjs` |
| Model updates | `frontend/src/components/ModelUpdates.tsx` | via `lib/modelUpdates.mjs` |
| Developer model overrides | `frontend/src/components/DeveloperModels.tsx` | in Advanced (L51) |
| CSS | `frontend/src/styles/aiSettings.css` | 3-437 |

## 2. Element inventory (visual order)

1. **Plain view** `.ai-plain` (`:1306-1319`): `h2 How Conrod reads photos`; state line (`choiceLine`: what is picked); VRAM note (`role=status`); two choice cards:
   - **On this PC** (`:1224-1271`): title, `In use` flag, cost line, status + detail, model-size radios (`Model size`, recommended tag), download progress bar (`aria-label="Download progress"`), action (`Download` / `Try again` / `Not enough video memory` / `Use this PC` + switch), model-updates block, reader packs block.
   - **Online helper** (`:1273-1303`): title, `In use`, cost, service list (`Runs on this PC`, `Needs a key`, per-service cost) or `No other helper is set up.` + `Add a helper service`, note `Prices are estimates. Each service bills you directly.`
2. **Advanced fold** `.ai-adv` (`:1321-1363`): summary `Advanced` + hint; summary strip (dot + text); `AI services` head + sub; `How work is shared` segmented (`SHARING`) + hint + pool count `{models} in the pool · {services}` / `Nothing in the pool yet`; grid of built-in card, service cards, add tile; `IdentifyConcurrency`.
3. **Built-in card** (`:905-924`): head dot + name + `own` tag, note, `Free. Nothing is uploaded.`, `Reads photos` group with vision model rows, reader packs, `Makes decisions` group with decider rows and cloud-serving note, foot `Always available`.
4. **Built-in model row** (`:736-805`): switch or Download/Try again/Not enough video memory; name + meta (`on this PC`, `not downloaded`, `{size} · not downloaded`, `Downloaded, switched off`, `not out yet`); progress bar; needs line; failure line; size block.
5. **Reader packs** (`:821-903`): `Reader` select, hint `Applies to every album…`, `Download all ({size})`, licence note, rows (name, state word `Ready`/`In use`/`Downloading {pct}%`/`Queued`/`Download failed`/`Not out yet`, reads line, needs line, progress, failure, actions `Retry`/`Download`/`Use this one`/`Delete` → `Remove?` `Remove`/`Keep`).
6. **Service card** (`:926-974`): head dot + title (`{service} · {host}` for Ollama) + tag, note, key/host input, cost line, test reason `Not connected: {reason}`, `Reads photos` Vision pick, `Makes decisions` Decisions pick (+ meta), `Thinking` switch + hint, foot `Enabled` switch, `Remove`, `Test`/`Ready`/`Try again`/`Testing…`.
7. **Add tile** (`:976-997`): `+ Add service`, hint listing providers, popup menu of services (`Added` when present).
8. **Helpers list** (`:1365-1369`): `Photo helpers`, sub, one row per helper: switch, title, model line or `+N more` popup (`Models in use`), status dot + word, action button, why note.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Helper switch | `toggleHelper` → `onChange` for each simple key | `:1006-1009` |
| Helper action | download / retry / use-pc / open advanced | `:1106-1115` |
| Download built-in | `engine.installModels(ids)` or `installDecider()`; poll `modelsStatus` 1 s | `:637-681` |
| Reader pack | `engine.installModels([id])`, `engine.removePack(pack)`, `onChange('vlm_pack')` | `:360-422` |
| Model size | `onChange('model_size', …)`, `engine.installModels(ids)`, `engine.removeModelSize` | `:443-479` |
| Model updates | `engine.checkModelUpdates()`, `engine.installModelUpdate(id)` | `:495-547` |
| Service add/remove/patch | `onChange('vlm_services')`, `onChange('moments_services')` | `:567-584` |
| Test service | `ollamaModels` / `openRouterCheck` / `openCodeCheck` / `providerModels` | `:586-625` |
| Sharing mode | `onChange('vlm_strategy'/'moments_strategy')` | `:574-578` |
| Enabled / Thinking | patch card | `:959-969` |
| Seats | `saveSettings` via `IdentifyConcurrency` | L48 |

Bridge (`bridge/api.rs`): `models_status`, `model_overrides`, `install_models`, `install_decider`,
`check_model_updates`, `install_model_update`, `remove_pack`, `remove_model_size`,
`ollama_models`, `provider_models`, `decision_models`, `open_router_check`, `open_code_check`,
`save_settings`.
conrod-view: `ai_card.rs` (`helpers`, `service_types`, `cards_from_draft`, `add_service`,
`remove_service`, `patch_service`, `vision_candidates`, `decision_candidates`, `helper_view`,
`summary_text`, `pool_count`, `moments_status`, `check_outcome`, `builtin_row_states`,
`reader_packs`, `pack_state`, `pack_actions`, `vram_notice`, `needs_line`, `size_words`…),
`vision.rs`, `surface.rs` (`concurrency_view`, `vram_view`), `settings.rs` (fields/sections).

## 4. Navigation

A section inside Settings → Photo reading (`Settings.tsx:514-543`); all controls are inline, menus
are anchored popovers. No crumbs of its own. Focus: card order; Esc closes the add menu / helper
popup (`:231-244`).

## 5. Baseline PNGs

`target/slint/baseline/react/ai-settings-dark.png` / `-light.png`,
`settings-photo-reading-dark.png` / `-light.png`, `settings-advanced-*.png` (workflow order).

## 6. Lane split advice

Far more than ~600 Slint lines (plain cards + advanced services + packs + sizes + updates). Split:

- **L52a — plain view + built-in card**: `ui/panel/settings/ai.slint` (plain choice cards, built-in card,
  model rows, reader packs, size block), `src/screens/ai_settings.rs` (plain state, installs).
- **L52b — advanced services**: `ui/panel/settings/ai-services.slint` (sharing bar, service cards,
  add tile, model pickers, thinking, tests, updates), `ui/panel/settings/ai-concurrency.slint`
  (reuse L48's IdentifyConcurrency), `src/screens/ai_services.rs`.

Boundary: `ai.slint` ends at the `Advanced` summary; `ai-services.slint` is its body.

## 7. Dependencies and gaps

Depends on: L51 (Settings host), L48 (`IdentifyConcurrency`), L30 (model state is engine data, no
images), L12 kit (`Switch`, `Select`, `Segmented`, `ProgressBar`, `Chip`, `Section`), L24
(`ai_card.rs`, `vision.rs`, `surface.rs`).

Gaps:
- The card is 1,372 React lines with dozens of engine round-trips; `ai_card.rs` covers the words and
  card shapes but the controller (polling, install tracking, timers) has no Rust counterpart yet.
- `provider_models`/`decision_models` exist in `api.rs`; `describe_image` does not.
- `modelSize.mjs` and `modelUpdates.mjs` are addendum ports (`L52`), no conrod-view modules seen.
- `anchoredMenu.mjs` is not ported; Slint menus must clamp.
