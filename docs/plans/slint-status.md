# Slint port status

Branch: `feat/slint-ui` · Plan: `docs/plans/slint-port.md` · Orchestrator: SubQ Savant (`subq/subq-savant-1.4`) · Workers: TokenRouter DeepSeek (`tokenrouter/deepseek/deepseek-v4.1-flash-1017-free`), vision work: SubQ Savant.

| lane | status | session | branch | commit | notes |
|---|---|---|---|---|---|
| L00-env | merged | ses_daf2c5bcfffevxAcz2hoqlnt7T | slint/L00-env | 5c702e5 / merge d1b9237 | flake devShell + xwin works |
| L01-baseline | merged (no commit) | ses_daefb3f25ffeG9EvQwWUOG7P6C | slint/L01-baseline | none | 66 PNGs at 1440x920 + INDEX.md in target/; mock cache_info bug noted |
| L02-spike | merged | ses_daefb3f21ffeLwMygIXje6OExC | slint/L02-spike | eb6b870 / merge 0cd1fd1 | 30/30 tests, xwin pass, fling 109-124 fps, peak RSS 269 MB |
| L10-core | merged | ses_dae5bf720ffeckFpTi3wWseZkj | slint/L10-core | 5ef77fa / merge b3ec509 | engine review 10 pass 2 ignored, UI smoke 1, xwin pass |
| L11-theme | running | ses_dadda26deffezALjDrRptIx5hq | slint/L11-theme | | Wave 1 |
| L12-kit | todo | | | | |
| L20-P1 | running | ses_dadda26d9ffewf8XZOqffquMVU | slint/L20-P1 | | Wave 2 |
| L21-P2 | todo | | | | |
| L22-P3 | todo | | | | |
| L23-P4 | todo | | | | |
| L24-P5 | todo | | | | |
| L26-mock | todo | | | | |
| L30-images | todo | | | | |
| L31-grid | todo | | | | |
| L32-stacks | todo | | | | |
| L33-strip-loupe | todo | | | | |
| L34-shell | todo | | | | |
| L40-review-top | todo | | | | |
| L41-review-body | todo | | | | |
| L42-inspector | todo | | | | |
| L43-detections | todo | | | | |
| L44-review-sheets | todo | | | | |
| L45-loupe-compare | todo | | | | |
| L46-import | todo | | | | |
| L47-scan | todo | | | | |
| L48-identify | todo | | | | |
| L49-library | todo | | | | |
| L50-known-bench | todo | | | | |
| L51-settings | todo | | | | |
| L52-ai-settings | todo | | | | |
| L53-wizard-lr | todo | | | | |
| L60-os | todo | | | | |
| L61-updater | todo | | | | |
| L70-parity | todo | | | | |
| L71-cutover | todo | | | | |

## Environment notes

- Main checkout was at `e29d82d`; fast-forwarded to `origin/main` `2138989` ("chore: release v1.0.5") on 2026-12-08.
- The worktree had a CRLF-vs-LF flip on 463 files; restored from the index (content identical, line endings only).
- Untracked user work `crates/conrod-decider/examples/distill_batch.rs` (differed from the tracked version on main) was moved to `/tmp/opencode/conrod-pre-slint/` before the merge; `.serena/` was left in place.
- Repo version drift: the plan was written against beta.8; the current release is 1.0.5. Updater gates must upgrade from the installed Tauri release to the Slint build, and the cutover bumps the version above 1.0.5.
