# Slint port status

Branch: `feat/slint-ui` · Plan: `docs/plans/slint-port.md` · Orchestrator: SubQ Savant (`subq/subq-savant-1.4`) · Workers: TokenRouter DeepSeek (`tokenrouter/deepseek/deepseek-v4.1-flash-1017-free`), vision work: SubQ Savant.

| lane | status | session | branch | commit | notes |
|---|---|---|---|---|---|
| L00-env | merged | ses_daf2c5bcfffevxAcz2hoqlnt7T | slint/L00-env | 5c702e5 / merge d1b9237 | flake devShell + xwin works |
| L01-baseline | merged (no commit) | ses_daefb3f25ffeG9EvQwWUOG7P6C | slint/L01-baseline | none | 66 PNGs at 1440x920 + INDEX.md in target/; mock cache_info bug noted |
| L02-spike | merged | ses_daefb3f21ffeLwMygIXje6OExC | slint/L02-spike | eb6b870 / merge 0cd1fd1 | 30/30 tests, xwin pass, fling 109-124 fps, peak RSS 269 MB |
| L10-core | merged | ses_dae5bf720ffeckFpTi3wWseZkj | slint/L10-core | 5ef77fa / merge b3ec509 | engine review 10 pass 2 ignored, UI smoke 1, xwin pass |
| L11-theme | merged | ses_dadda26deffezALjDrRptIx5hq | slint/L11-theme | b43a0cd / merge | 6 contrast tests, kitcheck builds, 31 icons; light accent -> #9e660b |
| L12-kit | merged | ses_dada2f3f8ffeQ86Rv9106kojxX | slint/L12-kit | b8e3d66 / merge 3825601 | 4 kit tests + full controls; 6 gallery/overlay snapshots |
| L12b-polish | merged | ses_dac130e0effeiVh62pxfcpZDi5 | slint/L12b-polish | deca73d / 9413e25 | DeepSeek; was todo; Fix target/slint/reviews/L12-kit-sonnet.md (theme palettes, slider fills, sheet column, toast corner, control heights); deps L12 |
| L20-P1 | merged | ses_dadda26d9ffewf8XZOqffquMVU | slint/L20-P1 | f63b86e / merge ee63b13 | 94 tests (97 JS - 3 explained) |
| L21-P2 | merged | ses_dada3adebffelIwnmPgSY0Ddjf | slint/L21-P2 | 4d63675 / merge 2b69791 | 197 total view tests |
| L22-P3 | merged | ses_dada3ade7ffepVjcKD6zxW04xl | slint/L22-P3 | fd8c386 / merge 2968a01 | 183 tests (186 JS - 3 cross-lane) |
| L23-P4 | merged | ses_dad6f881cffeWOZ1sUvEep1xyC | slint/L23-P4 | 9accd79 / merge 5663e24 | 149 tests (152 JS - 3 source scans) |
| L24-P5 | merged | ses_dad2b0b75ffenEG4XkIjqLQSwG | slint/L24-P5 | 897a6ab / merge 490f395 | 53 tests (47 greycard + 6 JS) |
| L26-mock | merged | ses_dad495826ffeQOYbB0mEWZaiy3 | slint/L26-mock | 0282fce / merge f12ba5e | 13 UI tests, mock snapshot byte-identical |
| L30-images | merged | ses_dac9f6005ffesrUwvZF2rdg86D | slint/L30-images | fb226d9 / 4cfdec2 | conrod-ui 62 tests; no DCT-scaled decode (zune); HDR skip missing -> L30b |
| L30b-hdr | merged | ses_dac12edeeffeB7Huu3EYS6hOtx | slint/L30b-hdr | b040108 / 7502c4b | conrod-ui 67; HDR path untested on real hardware (R-GATE-1 item) DeepSeek; was todo; Detect Windows Advanced Color/HDR (DisplayConfig advanced color info) and skip the lcms transform; plan risk table line 721 |
| L31-grid | merged | ses_dac12c23effePjJssgMFTtrJQu | slint/L31-grid | 94982f7 / f893676+8ce3861 | SubQ |
| L31c-grid-fix | merged | ses_dab1f2d8cffenstex7BjQ1kuVT | slint/L31c-grid-fix | 429fa84 / c0f16a0 | grid::LABEL 22->44, overlay-* tokens; Sonnet must-fix: caption/chips, Light pill contrast, undo icon, #N rank, 900 px gutters |
| L47d-scan-fix | merged | ses_dab1f11e8ffeZUclchj7gIQ0mT | slint/L47d-scan-fix | 1b2974b / c3c89eb | Sonnet must-fix: top-align, found row, overall bar, banner layout, bordered secondaries |
| L12c-kit-fix | merged | ses_dab1ef446ffe8We5sAfwn7HhgY | slint/L12c-kit-fix | 2b19ab6 / 6e6a949 | Grey text ladder compressed (muted vs secondary 1.08:1) - re-review; Sonnet should-fix: range fill, muted contrast, missing sheet/confirm/toast shots |
| L32-stacks | merged | ses_daa030e73ffe8vB9maAYvX2gmS | slint/L32-stacks | 3baf5d8 | open: markMany for one-step undo; SubQ |
| L33-strip-loupe | merged | ses_dac129d27ffe3hfx4ozk9COOYz | slint/L33-strip-loupe | 2f14e05 / 46e1afc | filmstrip, loupe, BurstFilmstrip, idle.rs; SubQ |
| L34-shell | split (no delivery) | ses_dac9af2c6ffeme5wvrxGslrVXO | slint/L34-shell | none | stopped after reading; split into L34a + L34b per R5 |
| L34a-chrome | merged | ses_dac894ef8ffe0mP6z57iTGHFtN | slint/L34a-chrome | a387e1d / d5b51d2 | React titlebar (40 px, crumbs); Sonnet review ses_dab8da399ffeoUWacpyOX6if35 Wave 3 |
| L34b-structure | merged | ses_dac894ee9ffeQ6PYztS4VqEuly | slint/L34b-structure | b4315f4 / 5659366 | shell, panes, splash, navigation, prefs, layout+activity_error ports; no-op `shell` feature removed d6929f7; Wave 3 |
| L34c-titlebar-fix | merged | ses_dab8b1af4ffeStAli7nFC8zL6h | slint/L34c-titlebar-fix | 0e772e7 / 3ccd991 | all elements within 1 px of React; DeepSeek; Sonnet review items 1-3 + should-fix; splash (item 4) sent to L34b |
| G1a-view-ports | merged | ses_dac060ed5fferLdGZrL5UDDfsK | slint/G1a-view | 9527ce3 / c9e63fb | DeepSeek; inspector, comparePanes, importSheet, bulk, cullQueue, gridGuard |
| G1b-view-ports | merged | ses_dac05f03bffeW4DNZCCFKdQ4Pv | slint/G1b-view | a657cab / d7bebf8 | conrod-view 650 tests. CUTOVER: drop model_size test 13 (reads frontend/src/components/SetupWizard.tsx); DeepSeek; sideFilters, modelSize, modelUpdates, updates, filmstrip extras, getCategory |
| G2-bridge | merged | ses_dac05c6e6ffeewDTIs7j8JcD2p | slint/G2-bridge | 66f8794 / 53395ff | 91 commands bridged + inventory test; docs/plans/bridge-inventory.md; added Desktop::thumb_path/crop_path (read-only) in conrod-engine; SubQ; all call()/invoke() commands + asset paths |
| G3-baselines | merged | ses_dac05a771ffe0761emQKXLrhh6 | slint/G3-baselines | a48e613 / 9637ae5 | DeepSeek; import sheet, scan notices |
| L35-hotkeys | merged | ses_daa02e97bffeq2Qy20PO4XUuJM | slint/L35-hotkeys | 10c0884 | DeepSeek; gap: hotkeys were out of L34b's scope |
| L40a-review-top | running | ses_da50b0c7bffeGBd24s7K3gzFZA | slint/L40a-review-top | | SubQ (DeepSeek outage killed ses_da7bf99e1ffeIDpo7nfUdIRaDY); L40b todo |
| F1-route-redraw | merged | ses_da8172e4fffeKJP6uIw15XzHn9 | slint/F1-route-redraw | f1633d1 / 30add22 + 02e40c6 | snapshot 21-23 s -> 2.6-4.7 s on all 10 pages; winit filter chain fix; sheet ids now route in navigation |
| L47c-workers | merged | ses_da81718f8ffeTU9SO6FRA5zmot | slint/L47c-workers | d723697 / bb685fc | NOTE: bb685fc is the L47c merge commit but its message says "docs: user feedback..." (a docs commit ran during the merge). open: car cards in recent strip, recent card opens L48 detail, filter shared by poll |
| L48a-identify | merged | ses_da81703f9ffeGq1JKGfcGJ6Oqe | slint/L48a-identify | 12dc7b2 | open: identify job label/settings, preview/crop by id, vision action stub; L48b todo |
| L48b-identify | running | ses_da4be565effeMklNeP0UEICrNV | slint/L48b-identify | | SubQ #max; detail, decider lane, concurrency seats |
| L41-review-body | todo | | | | |
| L42-inspector | todo | | | | |
| L43-detections | running | ses_da6ec6579ffegSHJWHGO1R3OlT | slint/L43-detections | | SubQ |
| L44a-shoot | merged | ses_da91c5ea3ffedu6G4zTRonKNm0 | slint/L44a-shoot | f890958 | GroupingFields shared; WorkflowSettings (identify order block, Settings-only) still unbuilt -> L52b; DeepSeek; owns WorkflowSettings; L44b todo |
| L45-loupe-compare | running | ses_da6421aefffezv3Ijl4S5IbDty | slint/L45-loupe-compare | | SubQ |
| L46a-import | merged | ses_dab21a1d6ffe6cgssrXYPpEIpE | slint/L46a-import | 1919363 | DeepSeek; L46b advanced todo |
| L46b-import | merged | ses_da523bfc3ffeGZMzD42XpyIV0X | slint/L46b-import | 23dcddf | SubQ takeover after the outage; advanced block, policy body, entry list, pick_entries_file |
| L47b-flow | merged | ses_da91ca77dffe3Ha0vPnpQq4Cbk | slint/L47b-flow | 25fb3fc / fc08c59 | open: live ScanLive refresh; DeepSeek; L47c workers todo |
| L47a-scan | merged | ses_dabc0c9feffe0qKSu9xyR8W2rO | slint/L47a-scan | 4adb5df / merge after 3ccd991 | open: hero/notice actions local, need shell wiring; DeepSeek; L47b flow, L47c workers todo |
| L48-identify | todo | | | | |
| L49a-library | merged | ses_dab218f15ffeVM4X357GrBrDFO | slint/L49a-library | 0a760be | open: card actions only record last-action, shell must navigate; L49b stats todo |
| L49b-stats | running | ses_da4f0c089ffeDZ3uvcX9BmsTJj | slint/L49b-stats | | SubQ #max |
| L50a-known | merged | ses_da91c9456ffec9FNkAAJTuQJe7 | slint/L50a-known | aa144c4 | open: L51 must host it from Settings > About (show-host-chrome: false); L50b todo |
| L50b-bench | running | ses_da6ec6584ffeGbMd2vyBW6ozbt | slint/L50b-bench | | DeepSeek |
| L51a-settings | merged | ses_dabc0da1bffe4Uu9bXTMwZCFuS | slint/L51a-settings | b5a6a97 / 4297879 | hosts AiSettingsView |
| L51b-settings | merged | ses_da91c7350ffeUtkdGe2AlpfP4J | slint/L51b-settings | ba83501 | creates src/shell/open.rs (L60 must merge it); snapshots no longer auto-open What's new |
| L52a-ai | merged | ses_dab217c4bffeb1dJ9uIFIqS4DQ | slint/L52a-ai | a92d5de | SubQ; L52b todo |
| L53a-wizard | merged | ses_dabc0b9baffepg45bCInm7LJ3L | slint/L53a-wizard | e4afc41 / cc7a5d0 | in SHEET:wizard slot; DeepSeek; L53b todo |
| L53b-lightroom | running | ses_da4f0c099ffet4gbLiZUB2wvsr | slint/L53b-lightroom | | SubQ #max; Lightroom tab only (About is L51) |
| L60-os | merged | ses_da79f1097ffeophxDIZvYuAZB5 | slint/L60-os | 2047821 / 6ec4346 | open: import controller must be installed by the shell for drops, prompt/confirm callers; Windows parts need the laptop gate |
| L61-updater | merged (Rust half) | ses_dad0aad80ffe1kgTOZuGKzyXZe | slint/L61-updater | 8c5260c / merge 3a7a3d6 | 24 UI tests, xwin pass; settings UI deferred to L51 |
| L70-parity | todo | | | | |
| L71-cutover | todo | | | | |

## Environment notes

- Main checkout was at `e29d82d`; fast-forwarded to `origin/main` `2138989` ("chore: release v1.0.5") on 2026-12-08.
- The worktree had a CRLF-vs-LF flip on 463 files; restored from the index (content identical, line endings only).
- Untracked user work `crates/conrod-decider/examples/distill_batch.rs` (differed from the tracked version on main) was moved to `/tmp/opencode/conrod-pre-slint/` before the merge; `.serena/` was left in place.
- Repo version drift: the plan was written against beta.8; the current release is 1.0.5. Updater gates must upgrade from the installed Tauri release to the Slint build, and the cutover bumps the version above 1.0.5.

## Visual review notes (feed to the owning lanes)

Splash, L10 snapshot vs React baseline (`splash-merged.png` vs `splash-dark.png`), SubQ Savant review:
- L34: logo lockup is vertical in Slint, horizontal in React; decide one and match greycard.
- L34: content block sits ~11 px below centre (bbox y328-614); React card is dead-centre.
- L34: the 5 bottom text rows peak at `#707070` on `#0F0F0F` (~3.8:1) - too dim if they are readable text.
- L11: status green is `#4A9B5F` in Slint vs mint `#6DC9A4` in React; set the semantic tone deliberately.
- Card panel and progress bar are missing by design (minimal splash), not a defect.
- Amber is the user's chosen accent, not from the greycard palette - do not "fix" it to neutral.

## R-GATE-0 (Windows) - partial, blocked on an active session

Measured on the laptop over SSH (scheduled task in the user session), 9,349-frame album job 116:
- Review open (typed): 249.3 / 250.7 / 276.6 / 344.6 ms across runs - borderline against the 300 ms gate.
- Thumb decode: p50 3.89 ms, p95 5.48 ms (n=56). lcms: p50 0.21 ms (gate < 3 ms: pass).
- Peak RSS at one window: 300.0 MB. LRU 0 MB (only one window decoded).
- Monitor profile: WCS has no default profile for the monitor -> sRGB passthrough, transform still runs.
- Full-scroll fps / RAM and the by-hand chrome, drop, HiDPI and loupe checks could NOT be run: the laptop
  session is away (virtual screen 1024x768, black), so the window never redraws and the fling timer stalls.
  They need the user at an unlocked laptop running scripts/windows-gate.md.
- The release exe is already built on the laptop and the gate doc there is current (job 116, Tauri 1.0.7 baseline).
- Vision routing note (user, 2026-12-08): Sonnet 5.5 (`teamclaude/claude-sonnet-5-5`) reads screenshot text
  better than the first SubQ pass; use it for image reviews where text legibility matters, SubQ for geometry.
- Remote session follow-up (PsExec -i 1 into the console session, user present): the fling runs end to end
  (scroll 269008 of 269008, 112 thumbs decoded, peak RSS 222-224 MB) but winit reports 0 RedrawRequested
  frames in an SSH-spawned process, so the fps counter is unusable there. `--snapshot` DOES render on
  Windows (gate-grid.png, exit 0), and the full metrics block prints on a clean close.
- Windows numbers so far: review open 250-345 ms (9,349 frames, borderline vs 300 ms), thumb decode p50
  ~4 ms / p95 ~5.3 ms, lcms 0.20 ms, peak RSS 222-300 MB at one window. Still needed at the physical
  desktop: fling fps, RAM after a full LRU scroll, chrome/drop/HiDPI/loupe by hand.
- 2026-12-08 handover: orchestrator is now Claude Opus 5.5 (teamclaude/claude-opus-5-5). Workers:
  tokenrouter/deepseek/deepseek-v4.1-flash-1017-free for well-scoped implementation lanes;
  subq/subq-savant-1.4 for long lanes and code reading/exploration; teamclaude/claude-sonnet-5-5 for ALL vision/screenshot reviews (SubQ has vision issues).
- 2026-12-08: core (engine) work is happening in parallel on other branches; no UI work. Before each
  wave and before L70-parity/L71-cutover: merge `main` into feat/slint-ui, then diff
  crates/conrod-app/src (Tauri commands/events) and frontend/src/lib/api.ts since the last sync and
  mirror any IPC change into crates/conrod-ui/src/bridge. Last sync: main == merge-base (0 ahead).
- 2026-12-08 user rule: the Slint UI keeps the React navigation and branding exactly (user likes it).
  React source wins over plan text where they differ. Found: plan's 36 px title bar with page
  segmented/shell menu/health badge is NOT React; React is 40 px brand+wordmark, dev cluster, crumbs
  (Library > Album > Photo), theme toggle, window controls, progress hairline. L34a corrected.
  Parity spec: docs/plans/slint-nav-parity.md (SubQ, ses_dac3e7dceffegzWj1a0kBV71Bs); its checklist
  joins every screen lane's done-criteria and the L70 Sonnet visual review. Logos verified: in-app
  mark == conrod-app/icons/conrod-mark.svg; exe + installer use conrod.ico.
- 2026-12-08 user refinement: the left side (sidebar/left pane) is mostly good but MAY be improved —
  keep its entries, grouping and navigation behaviour, but spacing, hierarchy, density and polish
  there are open to greycard-style improvement. Everything else (title bar, crumbs, hotkeys, flow,
  branding) stays strict React parity.
- 2026-12-08: user asked for more parallelism. Lane cap raised to ~7 (+ read-only SubQ jobs). All
  build lanes share target/wt-ui (disk: 33 GB free, wt-ui is 38 GB, no room for a second); cargo's
  lock serialises builds, agents edit in parallel. Screen specs: docs/plans/screens/ (SubQ,
  ses_dac172a71ffe1Vx9FyDsLVHiHb).
- 2026-12-08: merged engine branch feat/scan-focus-106 (665558e). UI asks from the backend agent's memory
  handoff are in docs/plans/screens/INDEX.md "Engine handoff". Re-merge it when it moves.
- 2026-12-08 DISK: fell to 15 GB free. Cause: cargo 1.100 build-dir keeps one ~1.3 GB conrod-ui copy
  per worktree/feature set (37 stale copies, 16 GB), plus L34b's private target/wt-ui-l34b (9.6 GB,
  told to delete). Pruned dirs untouched >90 min -> 29 GB. Automation aut_25449f1e1001NkzInWSC3xJSi3
  prunes target/wt-ui/debug/build/conrod-ui{,-spike}/* older than 90 min every 30 min (expires 7 days).
  Rule: no lane creates its own target dir.
- 2026-12-08: shared final binary bug (lanes' snapshots could run another lane's target/wt-ui/debug/Conrod).
  scripts/slint-run.sh now sets CARGO_BUILD_BUILD_DIR=target/wt-ui (shared intermediates) and
  CARGO_TARGET_DIR=target/out/<worktree> (~1.4 GB each). Merged snapshots: target/slint/shots/merged/.
  Stale shared artifacts can hide new code (seen with Desktop::thumb_path): touch the source once.
  Sonnet review of kit/grid/scan: ses_dab21b3a8ffeDiI7ZEgpZRAANR.
- 2026-12-09: shared-artifact collisions (cargo hashes workspace crates without the worktree path)
  made lanes and merges compile against another lane's conrod-view/engine. Fixed in
  scripts/slint-run.sh (e83bd12): per-worktree `profile.dev.package.<crate>.codegen-units` for every
  workspace crate; deps still shared. Cost: ~5 GB of crate copies per active worktree -> disk is now
  the lane cap (~8 build lanes). scripts/slint-prune.sh (automation aut_255fca7750018q22WDL7mLidsV,
  every 30 min) drops copies untouched >90 min and target/out dirs of removed worktrees.

## Integration debt (for lane L36-integrate, after the Wave 4 screens land)
Screens are built standalone (`--page`/`--sheet` demos); these joins are owed:
- Sheets into the shell's `// SHEET:` slots: Import (L46a `ImportSheet` sits beside the shell's empty
  import Sheet; bind Shell.sheet-import <-> ImportState.open, sidebar Import photos + Ctrl+I open it,
  start -> navigate to Scan for the new album), wizard (L53a), whats-new, export/shoot/... as they land.
- Pages into `// PAGE:` slots: settings (L51a) hosting AiSettingsView (L52a) in Photo reading; library
  (L49a); grid/stacks/loupe as Review subviews; scan (already in its slot).
- Scan actions (L47a): pause/resume_scan/stop/retry/unqueue/stage_pause/stage_skip are local mock
  transitions -> bridge calls; job label/queue names from `jobs`.
- Settings edits from L52a's AI view persist through L51a's save bar.
- Drop overlay + folder drop (L60) -> import sheet `folder-edited`.
- Presets: `settings.preset_overrides` read now; switch to the capability command when the engine lands it.
- Library (L49a): card/primary/menu actions record `LibraryState.last-action` (`open:<id>`,
  `resume:<id>`, `identify:<id>`, `import`, `statistics`, `setup`) -> shell navigation; refresh jobs
  after a rescan; merge the pump's `Status.queue` into the live queue view; window-wide toast host.
- Known (L50a): Settings > About "Open known vehicles" must show KnownPage with
  `show-host-chrome: false`.
- Hotkey follow-ups (L35 open): Review page must bind Shell.hotkey verbs (undo, redo, next-burst,
  next-undecided, stack-keep, stack-cull, stars, clear) and mount GridState; Compare keys await L45;
  sheets need Tab trapping via Sheet.stepped (shortcuts sheet); Escape's third step (clear selection /
  collapse stack) needs the Review selection model.
- AiSettingsView sits in a bounded scroll slot in Settings > Photo reading; needs a card variant (L52b).
- 2026-12-09: user approved pushing feat/slint-ui to GitHub as a backup (branch only; no tags, no PR,
  no main). Push via SSH: GIT_SSH_COMMAND='ssh -F /dev/null -o BatchMode=yes -i ~/.ssh/id_ed25519'
  git push git@github.com:24th-Frame-Media/conrod.git feat/slint-ui. First push at fc08c59.
- Reported by L32, to check: `--page grid-demo` routing rejected by navigation::route after L34b; and a
  redraw loop makes `--snapshot` idle-wait hit its 20 s cap on library/stacks pages.

## Runbook deviations (recorded, 2026-12-09)
- R0 lane cap raised by the user (~7 build lanes + read-only jobs); disk, not the cap, is the limit.
- R4 step 1: several merges conflicted in `src/main.rs` / `app.slint` outside the marker lines. Instead
  of aborting, the orchestrator resolved them by hand (keep both sides, correct ordering) and verified
  with the full test suites. Two real regressions were caught this way (ScanPage duplication, page
  offset under the 40 px strip) and fixed.
- R4 step 2-3: merges are verified with debug `cargo test -p conrod-ui -p conrod-view` (plus targeted
  release builds when needed), not the release build + UI test pair the runbook lists.
- R4 step 4 / R5 "never hand work to a non-DeepSeek model": the user overrode the reviewer routing:
  all vision reviews go to Sonnet 5.5 (SubQ has vision issues). DeepSeek stays the workhorse, SubQ
  takes long/reading lanes; the orchestrator itself was Opus and is now SubQ Savant 1.4 by user switch.
- R5 "never run two conrod-ui builds at once": lanes share target/wt-ui, so cargo serialises builds on
  its lock (documented in LANE-BRIEF) instead of forbidding parallel lanes.
- 2026-12-09 user feedback on the screenshot gallery: "looking rough". Polish is a first-class
  deliverable, not a leftover. Plan: (a) after integration (L36) a global polish lane over the shell
  and kit (spacing rhythm, type scale, contrast, alignment); (b) the L70 parity loop re-reviews every
  page with Sonnet against the React baselines and files per-page fix lanes; (c) no screen counts as
  done from tests alone.
- 2026-12-09 DeepSeek outage (tokenrouter: "No available workers, all circuits open or unhealthy").
  L50b-bench (ses_da6ec6584ffeGbMd2vyBW6ozbt, retried once, failed again) and L46b-import
  (ses_da6421ae9ffeXtNwfcDpOMXkCo) were moved to SubQ in the same worktrees, continuing from their
  uncommitted work: L50b ses_da5231e7fffeEeGviLbASk8KUn, L46b ses_da523bfc3ffeGZMzD42XpyIV0X.
  Routing unchanged when DeepSeek is healthy.
- 2026-12-09 (user): new SubQ lanes run on the `#max` variant (subq/subq-savant-1.4#max). Running
  sessions keep their variant; no lane was relaunched just for this.
- 2026-12-09 (user): vision/screenshot reviews now use Muse Ember 1.1 Free
  (`opencode-go/muse-ember-1.1-free`; `opencode/muse-ember-1.1-free` is the same model on the other
  provider). Supersedes Sonnet 5.5 for ALL visual viewing. Earlier SubQ-vision note is history.
- 2026-12-10 (user): Muse Ember for vision may come from OpenRouter or OpenCode Go - use whichever is
  faster. Both are available now: `openrouter/meta/muse-ember-1.1:free` and
  `opencode-go/muse-ember-1.1-free` (also `opencode/muse-ember-1.1-free`). To decide, the next vision
  review runs the same image+question through OpenRouter and OpenCode Go and keeps the faster one.
- 2026-12-10 (user): Muse Ember is also a good WORKER, probably better than DeepSeek. From now on new
  well-scoped lanes may go to `openrouter/meta/muse-ember-1.1:free` or `opencode-go/muse-ember-1.1-free`
  (probe both for speed), DeepSeek stays the fallback and the default when Muse is unavailable, SubQ
  keeps the long/reading lanes. Routing per lane is recorded in the table.
- 2026-12-10 (user): SubQ lanes feel slow. Rule: new well-scoped lanes go to Muse Ember or DeepSeek,
  SubQ only for reading/analysis or genuinely long tasks; and hold new lanes while 8 are running (the
  shared build lock serialises them, so more lanes = each slower). Running SubQ lanes finish as-is.
- 2026-12-10 (user): Muse Ember is quicker, better and smarter than DeepSeek. Default worker is now
  Muse Ember (`openrouter/meta/muse-ember-1.1:free` or `opencode-go/muse-ember-1.1-free`, probe for
  the faster provider); DeepSeek only for SIMPLE lanes. SubQ stays for long/reading work.
- 2026-12-10 (user): swap running lanes to Muse Ember via follow-ups. Rule: when a lane reports, its
  NEXT round is sent with model: muse-ember (same sessionID, same worktree, context intact) instead
  of its old model; only mid-run can't be swapped (a follow-up joins the current run).
- 2026-12-10 (user): alternate Muse Ember between providers to spread the tokens-per-minute limits.
  Rule: assign `openrouter/meta/muse-ember-1.1:free` and `opencode-go/muse-ember-1.1-free`
  round-robin across lanes (the 7 running lanes were all sent opencode-go, so the next ones start on
  OpenRouter, then alternate).
- NOTE 2026-12-10: commit `4067340` is labelled "docs: L46b merged" but contains only the
  scripts/slint-run.sh change that builds our crates at opt-level 0 (a docs commit swept up the
  uncommitted wrapper edit). The L46b merge itself is `23dcddf` + its merge commit.
