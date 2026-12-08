#!/usr/bin/env bash
# Run a command for the Slint port inside the dev shell.
#
#   scripts/slint-run.sh <worktree> cargo test -p conrod-ui
#   scripts/slint-run.sh <worktree> cargo run -p conrod-ui -- --mock --page kit --snapshot out.png
#
# Intermediate artifacts (deps, build scripts, test binaries) share one build dir across lanes,
# but each worktree gets its OWN final artifact dir, so `cargo run` / snapshots never execute
# another lane's `Conrod` binary. LD_LIBRARY_PATH is extended INSIDE the dev shell so the shell's
# library list (xkbcommon, wayland, vulkan) survives and libwebgpu_dawn.so is found.
set -euo pipefail
wt=${1:?usage: slint-run.sh <worktree> <command...>}
shift
wt=$(cd "$wt" && pwd)
repo=/mnt/nvme-1tb/code/src/photo/conrod
build=${SLINT_BUILD_DIR:-$repo/target/wt-ui}
out=${SLINT_TARGET_DIR:-$repo/target/out/$(basename "$wt")}
exec nix develop "$wt" -c bash -c '
  export CARGO_BUILD_BUILD_DIR="$0"
  export CARGO_TARGET_DIR="$1"
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
  export LD_LIBRARY_PATH="$0/debug/build${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  cd "$2"; shift 2
  exec "$@"
' "$build" "$out" "$wt" "$@"
