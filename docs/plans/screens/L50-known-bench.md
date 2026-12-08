# L50-known-bench · Known vehicles + Benchmark

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2
(§1.3: centre table + left pane sections). Reached from Settings (About → Known, and Benchmark in
Photo reading → Advanced).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Known vehicles page | `frontend/src/screens/Known.tsx` | `Cell` 17-50, `MergeDialog` 53-156, `Known` 159-525 |
| Benchmark page | `frontend/src/screens/Benchmark.tsx` | `ServerModelGroup` 37-71, `Benchmark` 76-268, `BenchZoom` 271-283 |
| Settings hosts | `frontend/src/screens/Settings.tsx` | catalog 398-413; benchmark fold 533-541 |
| CSS | `frontend/src/styles/screens.css` | 1203-1253, 1743, 2076, 2083-2093, 2103, 2112, 2120-2123, 2654-2655 |

## 2. Element inventory (visual order)

**Known** (`Known.tsx:276-523`):
1. Head: `h2 Known vehicles`, lede `Confirmed vehicle details reused across albums. A fresh reading always takes priority.`; actions `Import CSV`, `Export`, `Rebuild from albums`, `Remove all` (danger, disabled when empty).
2. Merge banner when picking a second car: `Merging from {plate}. Click "Merge with this" on another vehicle to combine.` + `Cancel`.
3. Tools: search (`Search vehicles`, placeholder `plate, make, model or team`), `{shown} of {rows} vehicles`, `Merge 2 selected vehicles…` (at exactly 2), `Clear selection (N)`, `+ Add vehicle`.
4. Add form: `Plate` (required) + `Make`, `Model`, `Colour`, `Team`, `Race number`, `Driver`, `Country`; `Cancel`, `Add`.
5. Table (`role=table`): header select, `Plate`, field labels, `Actions`; rows: checkbox (`Select {plate}`), editable plate cell, editable field cells (save on blur; Enter commits, Escape reverts, `aria-label="value"`), `Merge` / `Merge with this` / `Source`, remove × (`Remove`).
6. Empty: `No known vehicles yet` + `Add a plate above and it will be remembered on every shoot.`
7. Merge dialog (`MergeDialog`): `Merge vehicles`, sub `Merging {A} and {B}. Pick which values to keep or edit them directly.`, X; per field A/B choice buttons (titles `Keep {plate}'s value`, `No value`) + merged text input; `Cancel`, `Merge into {PLATE}` / `Merging…`.
8. Remove-all confirm: `Remove all known vehicles?`, `Remove N vehicles`, text `This clears the reusable vehicle registry…`, `This cannot be undone.`

**Benchmark** (`Benchmark.tsx:157-266`):
1. Intro: `Pick a sample of sharp photos, mark the truth, then score vision models against it.` + `Pick images` / `Repick` / `Picking…`.
2. Sample thumbs: image (click zooms), `↻` repick (title/aria `Repick this photo`), `✦` fill blanks (`Fill blanks from the current model`, `…` while asking), four truth inputs `make`, `model`, `colour`, `number`.
3. `Models`: one group per enabled VLM service (`{provider} · {host or model}`), model checkboxes, `No vision models found on this server`.
4. `Run benchmark` (disabled until models + truth + items), progress `role=status` + `Starting…` / engine detail, error line.
5. Results table: `#`, `Provider/model`, `Score`, `s/image`, `Errors`; row click expands a per-image table `Image` + four fields, mismatches in red, `error: {reason}`.
6. Zoom overlay (`BenchZoom`): full preview by image id; click backdrop or `Esc` closes.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Known load | `engine.known()` | `Known.tsx:173-176`; `api.rs::known` |
| Edit cell | `engine.saveKnown(v)` then reload | `:178-182`; `api.rs::save_known` |
| Remove row | `engine.deleteKnown(plate)`, toast `{plate} removed` | `:184-189`; `api.rs::delete_known` |
| Add vehicle | saves; an existing plate opens the merge dialog | `:191-207` |
| Plate conflict | opens merge dialog | `:209-224` |
| Import CSV | `call('import_known', {csv})`, toast `Imported {n} vehicles` | `:286-296` |
| Export | `call('export_known')` → CSV blob download `known-vehicles.csv` | `:297-311` |
| Rebuild | `call('seed_known')`, toast `Built registry from {n} subjects` | `:312-322` |
| Remove all | confirm → `engine.deleteAllKnown()` | `:503-522`; `api.rs::delete_all_known` |
| Merge execute | `saveKnown(merged)` then `deleteKnown` of the two old plates, toast `Merged A and B into T` | `:246-268` |
| Bench pick | `call('bench_pick')` | `Benchmark.tsx:89-95` |
| Repick one | `bench_pick` again, first unused | `:99-105` |
| Fill blanks | `call('describe_image', {path})`; truth persisted in localStorage `conrod.bench.truth` | `:108-121`, `:17-30` |
| Ollama models | `engine.ollamaModels(host)`, vision filter | `:44-51` |
| Run | `call('bench_run', {items, models})`, toast `Benchmark complete` | `:140-153` |
| Zoom | preview by image id; Esc closes | `:271-283` |

conrod-view: **none for either page**. There is no `known.rs` or `benchmark.rs` module; matching
helpers exist in `entry_check.rs` (`number_cars`, `vehicle_name`) and `shot.rs`/`format.rs` for
labels. This is the largest logic gap of the screen set.

Bridge: `known`, `save_known`, `delete_known`, `delete_all_known`, `seed_known` exist; missing
`import_known`, `export_known`, `bench_pick`, `bench_run`, `describe_image`, `ollama_models`
exists (`api.rs:368`).

## 4. Navigation

Both are sub-pages reached from Settings: Known through Settings → About → This library → `Open
known vehicles` (Settings swaps its centre to a catalog view, `Settings.tsx:398-413`), Benchmark
through Photo reading → Advanced → `Model benchmark` fold (`:533-541`). Back via `← Back to
settings` / the tab. Crumbs: `Library › Settings` (no extra crumb). Sidebar stays; right pane none.

## 5. Baseline PNGs

`target/slint/baseline/react/known-dark.png` / `-light.png`,
`benchmark-dark.png` / `benchmark-light.png`, `settings-about-*.png` (entry points),
`settings-photo-reading-*.png`.

## 6. Lane split advice

Two independent pages, each sizeable. Split:

- **L50a — Known vehicles**: `ui/panel/known.slint` (head, tools, add form, table, merge dialog,
  remove-all confirm), `src/screens/known.rs`.
- **L50b — Benchmark**: `ui/panel/benchmark.slint` (intro, sample thumbs, model groups, run,
  results, zoom), `src/screens/benchmark.rs`.

Boundary: nothing shared except `Sheet`/`Confirm`/`Table` kit pieces.

## 7. Dependencies and gaps

Depends on: L51 (Settings hosts both), L12 kit (`Table`-like list, `TextField`, `Checkbox`,
`ConfirmSheet`, `ProgressBar`), L30 previews for the zoom overlay.

Gaps:
- No `conrod-view` port for Known's merge/conflict rules or Benchmark's truth/score model.
- `api.rs` lacks `import_known`, `export_known`, `bench_pick`, `bench_run`, `describe_image`.
- CSV file pick and download (`FilePick`, Blob URL) need `rfd` and an OS save dialog (L60).
- Benchmark truth is localStorage-only (`conrod.bench.truth`); move to `ui-prefs.json`.
