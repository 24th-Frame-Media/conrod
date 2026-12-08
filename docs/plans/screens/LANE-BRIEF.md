# Shared brief for Wave 4 screen sub-lanes

Worktree <wt> is given in the lane prompt. FIRST, as its own shell call in <wt>:
`git switch -c slint/<lane> feat/slint-ui`.

Build: run EVERY cargo command (check, test, run, snapshots, xwin) through
`/mnt/nvme-1tb/code/src/photo/conrod/scripts/slint-run.sh <wt> cargo ...`. It enters the dev shell,
shares intermediate artifacts (target/wt-ui) but gives your worktree its own final binary dir
(target/out/<worktree>), so snapshots never run another lane's binary, and it sets LD_LIBRARY_PATH
correctly. Never set CARGO_TARGET_DIR yourself and never create a private target dir. If a build says a
method/item that exists in the source is missing, `touch` that source file once (stale shared artifact).
The equivalent by hand is
`nix develop <wt> -c env CARGO_TARGET_DIR=/mnt/nvme-1tb/code/src/photo/conrod/target/wt-ui CARGO_BUILD_JOBS=4 ...`
(shared with ~10 lanes: if cargo waits on a lock, wait; use long timeouts). Tests and snapshots:
APPEND `LD_LIBRARY_PATH=/mnt/nvme-1tb/code/src/photo/conrod/target/wt-ui/debug/build:$LD_LIBRARY_PATH`.
Slint is `=1.19.0` with the vendored femtovg patch: never change versions. Logs go to
/mnt/nvme-1tb/code/src/photo/conrod/target/logs/<lane>-<step>.txt.

Read first:
1. docs/plans/screens/<lane doc>.md (your spec: React sources, element inventory, behaviour, gaps).
2. docs/plans/screens/INDEX.md (ownership, Engine handoff requirements).
3. docs/plans/slint-nav-parity.md §8 (behaviour and structure follow React; look follows the
   tokens in crates/conrod-ui/ui/theme.slint: amber, Charcoal/Grey/Light, tight greycard sizing).
4. The React files your spec cites, and crates/conrod-ui/ui/controls.slint (use the kit controls;
   do not restyle them locally), crates/conrod-ui/src/bridge/{api,mock}.rs, the conrod-view modules
   your spec names (logic lives there; do not re-implement it in the UI).

Integration: build the screen as a standalone component in the files your spec's split names, with
a Rust controller. Expose it through `--page <id>` (and `--sheet <id>` for sheets) on mock data so
it can be snapshotted. The shell lanes (L34a/L34b) own app.slint's structure; keep your app.slint
change to ONE small hunk that shows your component for your page id. The orchestrator plugs it into
the shell slot when both land.

Rules: visible strings via @tr("..."), exact React wording. No placeholders, no TODO stubs. If a
needed bridge command is missing, use the mock and list it under Open as "needs G2-bridge: <cmd>".
Number fields for race numbers accept letters. Preset lists come from the backend (see Engine
handoff), never hardcoded. Copied greycard code keeps its GPL header + "// Adapted from greycard
<path> @0f3e037".

Done:
- `cargo test -p conrod-ui` green, with UI tests for the behaviours your spec lists (at least: each
  control found by accessible label, the main interactions).
- Snapshots: `cargo run -p conrod-ui -- --mock --page <id> --theme <t> --snapshot
  /mnt/nvme-1tb/code/src/photo/conrod/target/slint/shots/<lane>/<id>-<t>.png` for charcoal and
  light at the default 1440x920, plus charcoal at `--size 900x620` (add the flag if missing).
  Compare your PNGs against the React baselines your spec lists
  (target/slint/baseline/react/*.png) and fix differences in content and layout.
- `cargo xwin check --target x86_64-pc-windows-msvc -p conrod-ui` passes.
- Commit on slint/<lane>. Never push or merge.

Do not end your turn before the REPORT, with these headings:
## Done / ## Files / ## Commands / ## Tests / ## Snapshots / ## Deviations / ## Open / ## Commit
