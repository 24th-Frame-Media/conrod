# Bridge inventory: the React frontend's engine surface

Every action `frontend/src` sent, every arm `frontend/src/lib/mock.ts`
answered, and every command `crates/conrod-app` registered, against the bridge
function that now carries it in `crates/conrod-ui/src/bridge/api.rs`.

## How to read this

- **Source of the action list.** `call(...)` / `invoke(...)` sites in
  `frontend/src` (80 distinct actions), the `case '...'` arms of
  `frontend/src/lib/mock.ts` (60 arms), and the `Command` enum in
  `crates/conrod-engine/src/commands.rs` (90 variants). Every action in the
  first two is one of those variants; this table has one row per engine
  command plus `choose_folder`.
- **The Tauri handler.** `crates/conrod-app/src/main.rs:10` is one `command`
  that forwards `(action, args)` to `Desktop::dispatch` (`desktop.rs:1105`),
  which parses it into `Command` (`commands.rs:722`) and runs it
  (`desktop.rs:1132`). The *Engine handler* column is the `run` arm's line.
  `choose_folder` is the other Tauri command (`main.rs:29`).
- **Returns.** The React-side type where the call was typed; `Value` where it
  was not. The bridge returns `anyhow::Result<Value>` for every engine command
  today (the screens' lanes replace each reply with its struct), except
  `choose_folder` (`Option<String>`) and the asset accessors
  (`Option<PathBuf>`).
- **Mock.** The `mock.ts` arm that answered the action; where there is no arm
  the browser mock's `default` answered `null` (`mock.ts:1047`), and the Rust
  mock does the same.
- **Bridge.** The function in `api.rs`. `openCodeCheck` keeps its React
  spelling on the wire and becomes `open_code_check` in Rust.

## Coverage

- 91 rows: the 90 engine commands plus `choose_folder`.
- 80 engine actions plus `choose_folder` have at least one React caller; the
  rest are mock arms or engine commands with no caller yet.
- Asset paths (`thumb_path`, `preview_path`, `crop_path`, `cover_path`) are
  bridge methods, not engine commands; React built them into URLs with
  `asset()`.

## The table

| Command | Args | Returns | React callers | mock.ts | Engine handler | Bridge fn |
|---|---|---|---|---|---|---|
| `bootstrap` | - | `Bootstrap` | frontend/src/lib/api.ts:47 | mock.ts:828 | desktop.rs:1134 | `bootstrap` |
| `health` | - | `ModelInfo[]` | frontend/src/components/Maintenance.tsx:62<br>frontend/src/components/Maintenance.tsx:68<br>frontend/src/state/useEngine.ts:68<br>frontend/src/state/useEngine.ts:113 | mock.ts:647 | desktop.rs:1155 | `health` |
| `status` | - | `Status` | frontend/src/lib/api.ts:48 | mock.ts:844 | desktop.rs:1169 | `status` |
| `scan_status` | `{jobId}` | `ScanStatus` | frontend/src/state/useScanStatus.ts:49 | mock.ts:845 | desktop.rs:1170 | `scan_status` |
| `startup_status` | - | `StartupStatus` (the caller types it `unknown`) | frontend/src/state/useStartup.ts:43 | &mdash; (default: `null`) | desktop.rs:1171 | `startup_status` |
| `jobs` | - | `Job[]` | frontend/src/lib/api.ts:49 | mock.ts:865 | desktop.rs:1172 | `jobs` |
| `review` | `{jobId}` | `Review` | frontend/src/lib/api.ts:51 | mock.ts:948 | desktop.rs:1173 | `review` |
| `scan` | `ScanArgs`: `root?`/`jobId?`, `stage?`, `recursive?`, `profile?`, `label?`, the sheet's reader, grouping, workflow and override fields | `ScanStarted` | frontend/src/lib/api.ts:52 | mock.ts:965 | desktop.rs:1174 | `scan` |
| `pause` | - | `Status` | frontend/src/lib/api.ts:53 | mock.ts:1022 | desktop.rs:1175 | `pause` |
| `resume_scan` | - | `Status` | frontend/src/lib/api.ts:54 | mock.ts:1023 | desktop.rs:1176 | `resume_scan` |
| `stop` | - | `Status` | frontend/src/lib/api.ts:55 | mock.ts:1021 | desktop.rs:1177 | `stop` |
| `unqueue` | `{jobId}` | `Value` | frontend/src/lib/api.ts:57 | &mdash; (default: `null`) | desktop.rs:1205 | `unqueue` |
| `delete_job` | `{jobId}` | `null` | frontend/src/lib/api.ts:111 | mock.ts:1045 | desktop.rs:1206 | `delete_job` |
| `identify` | `{jobId, scope?, onlyNew?}` | `Value` | frontend/src/lib/api.ts:62 | mock.ts:981 | desktop.rs:1207 | `identify` |
| `identified` | `{jobId}` | `Identified` | frontend/src/lib/api.ts:84 | mock.ts:949 | desktop.rs:1210 | `identified` |
| `skip_identify` | `{jobId}` | `{ok, skipped}` | frontend/src/lib/api.ts:64 | &mdash; (default: `null`) | desktop.rs:1211 | `skip_identify` |
| `decision_models` | `{provider, host, apiKey, model}` | `DecisionModelsResponse` | frontend/src/lib/api.ts:124 | mock.ts:744 | desktop.rs:1212 | `decision_models` |
| `provider_models` | `{provider, host?, apiKey?, model?}` | `ProviderModelsResponse` | frontend/src/lib/api.ts:121 | mock.ts:732 | desktop.rs:1227 | `provider_models` |
| `openrouter_check` | `{key}` | `OpenRouterCheck` | frontend/src/lib/api.ts:125 | mock.ts:759 | desktop.rs:1235 | `open_router_check` |
| `openCodeCheck` | `{key}` | `OpenCodeCheck` | frontend/src/lib/api.ts:126 | mock.ts:762 | desktop.rs:1239 | `open_code_check` |
| `write` | `{jobId, dryRun?, embedInRaw?}` | `Value` | frontend/src/lib/api.ts:86 | &mdash; (default: `null`) | desktop.rs:1243 | `write` |
| `cancel_operation` | `{key}` | `null` | frontend/src/lib/api.ts:87 | mock.ts:1046 | desktop.rs:1246 | `cancel_operation` |
| `install_models` | `{ids?}` (`[]` = everything missing) | `Value` | frontend/src/components/Maintenance.tsx:68<br>frontend/src/lib/api.ts:96 | mock.ts:678 | desktop.rs:1256 | `install_models` |
| `remove_pack` | `{pack}` | `{pack, removed}` | frontend/src/lib/api.ts:102 | mock.ts:711 | desktop.rs:1263 | `remove_pack` |
| `remove_model_size` | `{model, size}` | `{model, size, removed}` | frontend/src/lib/api.ts:104 | mock.ts:701 | desktop.rs:1267 | `remove_model_size` |
| `check_model_updates` | - | `{checking}` | frontend/src/lib/api.ts:98 | mock.ts:635 | desktop.rs:1275 | `check_model_updates` |
| `install_model_update` | `{id}` | `{operation, id, progressId}` | frontend/src/lib/api.ts:100 | mock.ts:640 | desktop.rs:1276 | `install_model_update` |
| `models_status` | - | `ModelsStatus` | frontend/src/state/useEngine.ts:70<br>frontend/src/lib/api.ts:91 | mock.ts:604 | desktop.rs:1277 | `models_status` |
| `model_overrides` | - | `ModelOverrides` | frontend/src/lib/api.ts:93 | &mdash; (default: `null`) | desktop.rs:1278 | `model_overrides` |
| `decider_status` | - | `DeciderStatus` | frontend/src/lib/api.ts:88 | mock.ts:667 | desktop.rs:1279 | `decider_status` |
| `install_decider` | - | `Value` | frontend/src/lib/api.ts:89 | mock.ts:675 | desktop.rs:1280 | `install_decider` |
| `save_settings` | the settings object itself, as the args | `Settings` | frontend/src/components/SetupWizard.tsx:140<br>frontend/src/lib/api.ts:105 | mock.ts:1020 | desktop.rs:1281 | `save_settings` |
| `mark` | `{imageId, stars?, rejected?, picked?}` | `Value` | frontend/src/lib/api.ts:58 | mock.ts:997 | desktop.rs:1282 | `mark` |
| `edit_detection` | `{detectionId, ...fields}`; a field absent is untouched, `null` clears | `Value` | frontend/src/lib/api.ts:59 | mock.ts:1010 | desktop.rs:1283 | `edit_detection` |
| `preview` | `{imageId}` | `string` (the view JPEG's path) | frontend/src/lib/api.ts:60 | mock.ts:1015 | desktop.rs:1284 | `preview` |
| `known` | - | `KnownVehicle[]` | frontend/src/lib/api.ts:107 | mock.ts:1016 | desktop.rs:1285 | `known` |
| `export_known` | - | `string` (CSV) | frontend/src/screens/Known.tsx:301 | mock.ts:819 | desktop.rs:1290 | `export_known` |
| `import_known` | `{csv}` | `{written}` | frontend/src/screens/Known.tsx:291 | mock.ts:818 | desktop.rs:1291 | `import_known` |
| `seed_known` | `{jobId?}` | `{written}` | frontend/src/screens/Known.tsx:316<br>frontend/src/App.tsx:549 | mock.ts:817 | desktop.rs:1292 | `seed_known` |
| `import_entries` | `{csv}` | `{count}` | frontend/src/screens/Import.tsx:165 | mock.ts:820 | desktop.rs:1293 | `import_entries` |
| `save_known` | `KnownVehicle` fields (`plate`, `oldPlate?`, `make?`, ...) | `null` | frontend/src/lib/api.ts:108 | mock.ts:1017 | desktop.rs:1294 | `save_known` |
| `delete_known` | `{plate}` | `null` | frontend/src/lib/api.ts:109 | mock.ts:1018 | desktop.rs:1295 | `delete_known` |
| `delete_all_known` | - | `{removed}` | frontend/src/lib/api.ts:110 | mock.ts:1019 | desktop.rs:1296 | `delete_all_known` |
| `rescore` | `{jobId}` | `Value` | frontend/src/screens/Review.tsx:808<br>frontend/src/screens/Review.tsx:1186 | &mdash; (default: `null`) | desktop.rs:1297 | `rescore` |
| `rescan` | `{jobId}` | `Value` | frontend/src/screens/Library.tsx:185<br>frontend/src/screens/Review.tsx:1292 | &mdash; (default: `null`) | desktop.rs:1298 | `rescan` |
| `pick_keepers` | `{jobId}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1299 | `pick_keepers` |
| `focus_points` | `{jobId}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1300 | `focus_points` |
| `redetect` | `{jobId}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1301 | `redetect` |
| `composition` | `{jobId}` | `{jobId}` | &mdash; | mock.ts:989 | desktop.rs:1302 | `composition` |
| `collapse_copies` | `{jobId}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1303 | `collapse_copies` |
| `restore_copies` | `{jobId}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1304 | `restore_copies` |
| `taste_rank` | `{jobId, force?}` | `Value` | &mdash; | &mdash; (default: `null`) | desktop.rs:1305 | `taste_rank` |
| `group` | `{jobId}` | `Value` | frontend/src/screens/Review.tsx:795 | &mdash; (default: `null`) | desktop.rs:1306 | `group` |
| `regroup` | `{jobId}` | `Value` | frontend/src/screens/Review.tsx:1183 | &mdash; (default: `null`) | desktop.rs:1307 | `regroup` |
| `rerun_stage` | `{jobId, stage, full?, scope?}` | `{operation}` | frontend/src/lib/api.ts:67 | mock.ts:990 | desktop.rs:1308 | `rerun_stage` |
| `stage_pause` | `{jobId, stage, paused?}` | `Value` | frontend/src/lib/api.ts:77 | mock.ts:1026 | desktop.rs:1311 | `stage_pause` |
| `stage_skip` | `{jobId, stage, skip?}` | `Value` | frontend/src/lib/api.ts:78 | mock.ts:1026 (shared arm) | desktop.rs:1312 | `stage_skip` |
| `stage_rerun` | `{jobId, stage, full?}` | `Value` | frontend/src/lib/api.ts:79 | mock.ts:1026 (shared arm) | desktop.rs:1313 | `stage_rerun` |
| `accept_type_suggestion` | `{jobId, type}` | `{accepted, type, note?}` | frontend/src/lib/api.ts:83 | mock.ts:1039 | desktop.rs:1314 | `accept_type_suggestion` |
| `bulk_edit` | `{ids, number?, rejected?, bystander?, reviewed?}` | `{updated}` | frontend/src/App.tsx:548<br>frontend/src/App.tsx:558<br>frontend/src/lib/api.ts:85 | mock.ts:816 | desktop.rs:1317 | `bulk_edit` |
| `rename_job` | `{jobId, label?}` (blank = folder name) | `null` | frontend/src/screens/Library.tsx:179<br>frontend/src/screens/Review.tsx:1040 | mock.ts:815 | desktop.rs:1318 | `rename_job` |
| `update_job_settings` | `{jobId, patch}` | `Value` | frontend/src/lib/api.ts:118 | mock.ts:937 | desktop.rs:1319 | `update_job_settings` |
| `set_include_people` | `{jobId, value}` | `{ok, jobId, settings, operation}` | frontend/src/lib/api.ts:112 | &mdash; (default: `null`) | desktop.rs:1343 | `set_include_people` |
| `preset_policy` | `{preset, overrides, includePeople?, userDefaults?}` | `PolicySummary` | frontend/src/lib/api.ts:115 | mock.ts:920 | desktop.rs:1346 | `preset_policy` |
| `set_feature` | `{jobId, feature, value?}` (`null` = the preset's default) | `{ok, jobId, settings, operation, needsRescan, lanes}` | frontend/src/lib/api.ts:117 | mock.ts:927 | desktop.rs:1362 | `set_feature` |
| `summary` | `{jobId}` | `{images, counts}` | &mdash; | mock.ts:765 | desktop.rs:1365 | `summary` |
| `shoot_stats` | `{jobId}` | `ShootStats` | frontend/src/components/ShootStatsModal.tsx:57 | mock.ts:766 | desktop.rs:1366 | `shoot_stats` |
| `global_stats` | - | `GlobalStats` | frontend/src/components/GlobalStatsModal.tsx:38<br>frontend/src/lib/api.ts:50 | mock.ts:866 | desktop.rs:1367 | `global_stats` |
| `filling` | `{jobId}` | `Status` | frontend/src/state/useReview.ts:93 | &mdash; (default: `null`) | desktop.rs:1368 | `filling` |
| `cover` | `{jobId, full?}` | `{path, source} \| null` | frontend/src/screens/Library.tsx:64<br>frontend/src/screens/Library.tsx:72 | mock.ts:603 | desktop.rs:1369 | `cover` |
| `cache_info` | - | `CacheInfo` (`total` + per-kind rows) | frontend/src/components/Maintenance.tsx:24<br>frontend/src/components/Maintenance.tsx:41<br>frontend/src/components/Maintenance.tsx:95<br>frontend/src/components/Maintenance.tsx:125 | mock.ts:717 | desktop.rs:1370 | `cache_info` |
| `cache_clear` | `{orphaned?, previews?, jobId?}`; nothing is dropped unless asked | `{removed, freed}` | frontend/src/components/Maintenance.tsx:40 | &mdash; (default: `null`) | desktop.rs:1371 | `cache_clear` |
| `reset_identifications` | `{jobId?}` (every album when absent) | `Value` | frontend/src/screens/Review.tsx:1258 | &mdash; (default: `null`) | desktop.rs:1372 | `reset_identifications` |
| `reset_ratings` | `{jobId?}` | `Value` | frontend/src/screens/Review.tsx:1241 | &mdash; (default: `null`) | desktop.rs:1375 | `reset_ratings` |
| `reset_detections` | `{jobId?}` | `Value` | frontend/src/screens/Review.tsx:1275 | &mdash; (default: `null`) | desktop.rs:1376 | `reset_detections` |
| `reset_album` | `{jobId}` (required) | `Value` | frontend/src/screens/Review.tsx:1307 | &mdash; (default: `null`) | desktop.rs:1377 | `reset_album` |
| `reset_all` | - | `Value` | frontend/src/components/Maintenance.tsx:124 | &mdash; (default: `null`) | desktop.rs:1381 | `reset_all` |
| `ollama_models` | `{host?}` | `OllamaModelsResponse` | frontend/src/lib/api.ts:119 | mock.ts:719 | desktop.rs:1382 | `ollama_models` |
| `watch_status` | - | `{active, jobId}` | &mdash; | mock.ts:601 | desktop.rs:1388 | `watch_status` |
| `set_watch` | `{active, jobId?, path?, recursive?, interval?}` | the args echoed | &mdash; | mock.ts:602 | desktop.rs:1389 | `set_watch` |
| `bench_pick` | - | `BenchItem[]` | frontend/src/screens/Benchmark.tsx:92<br>frontend/src/screens/Benchmark.tsx:101 | &mdash; (default: `null`) | desktop.rs:1390 | `bench_pick` |
| `bench_run` | `{items, models}`: `items` are `{path, sharp, truth}`, `models` are `{serviceId, model}` | `ResultRow[]` | frontend/src/screens/Benchmark.tsx:144 | &mdash; (default: `null`) | desktop.rs:1391 | `bench_run` |
| `worker_limits` | - | `WorkerLimits` | frontend/src/lib/api.ts:106 | mock.ts:821 | desktop.rs:1392 | `worker_limits` |
| `describe_image` | `{path}` | `Record<string, string \| null>` (one image's vision fields) | frontend/src/screens/Benchmark.tsx:112 | &mdash; (default: `null`) | desktop.rs:1393 | `describe_image` |
| `lightroom_export` | `{jobId}` | `LightroomExport` | frontend/src/components/ExportSheet.tsx:47 | mock.ts:793 | desktop.rs:1394 | `lightroom_export` |
| `lightroom_pending` | `{dir?}` (`in` default, or `out`) | `LightroomPending` (rows or `{packages}`) | frontend/src/components/LightroomImport.tsx:44 | mock.ts:801 | desktop.rs:1395 | `lightroom_pending` |
| `lightroom_import` | `{jobId, catalog?}` | `LightroomImport` | frontend/src/components/LightroomImport.tsx:62 | mock.ts:810 | desktop.rs:1396 | `lightroom_import` |
| `lightroom_plugin_status` | - | `LightroomPluginStatus` | frontend/src/components/LightroomBridge.tsx:23 | &mdash; (default: `null`) | desktop.rs:1399 | `lightroom_plugin_status` |
| `install_lightroom_plugin` | - | `LightroomPluginAction` | frontend/src/components/LightroomBridge.tsx:37 | &mdash; (default: `null`) | desktop.rs:1400 | `install_lightroom_plugin` |
| `remove_lightroom_plugin` | - | `LightroomPluginAction` | frontend/src/components/LightroomBridge.tsx:51 | &mdash; (default: `null`) | desktop.rs:1401 | `remove_lightroom_plugin` |
| `choose_folder` | - | `string \| null` (a native picker, not an engine command) | frontend/src/lib/api.ts:38 (`invoke`) | &mdash; (`chooseFolder` mocked separately) | conrod-app main.rs:29 `choose_folder` | `choose_folder` |

## OS lane (not the engine; L60/L61)

These came from Tauri plugins or the webview, not from `Command`, so the
bridge does not port them. The Slint shell owns them.

| Action | React caller | Plugin |
|---|---|---|
| `getVersion` | `screens/Settings.tsx:3`, `state/hooks.ts:2` | `@tauri-apps/api/app` |
| `getCurrentWindow` / window events | `App.tsx:2`, `components/TitleBar.tsx:2`, `state/useEngine.ts:2` | `@tauri-apps/api/window` |
| `getCurrentWebview` | `state/hooks.ts:3` | `@tauri-apps/api/webview` |
| `listen` | `state/useDeciderProgress.ts:1`, `state/useEngine.ts:1`, `state/useIdentifyProgress.ts:1`, `state/useScanProgress.ts:1`, `state/useStartup.ts:1` | `@tauri-apps/api/event` |
| `openPath` | `components/ActivityBlock.tsx:15`, `components/DevStatus.tsx:2`, `screens/Settings.tsx:4` | `@tauri-apps/plugin-opener` |
| `openUrl` | `screens/Settings.tsx:4` | `@tauri-apps/plugin-opener` |
| `check` / install | `screens/Settings.tsx:5`, mock arm `check_update` (`mock.ts:718`) | `@tauri-apps/plugin-updater` |
| `relaunch` | `screens/Settings.tsx:6` | `@tauri-apps/plugin-process` |
| `window.prompt` | `screens/Library.tsx:91`, `screens/Review.tsx:1037` | webview |
| `window.confirm` | `components/LightroomBridge.tsx:47` | webview |

## Pending engine

- The capability registry (`capabilities::enabled_presets(&Settings)`,
  `Settings.preset_overrides`) is planned but not in the code. Nothing in the
  bridge invents it; when it lands it is one more command/args row here.
- The vehicle classifier's read reaches the UI through detection
  `attributes` (`class_label`, `class_conf`, `class_make`), not a command.
  `conrod_view::review::ReviewFrameFacts.classifier`
  (`ClassifierFacts { label, confidence }`) carries it for the inspector
  (`Inspector.tsx:41`, `frontend/src/lib/review.ts:178-184`).
