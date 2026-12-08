#!/usr/bin/env bash
# Run a command for the Slint port inside the dev shell with the shared target dir.
#
#   scripts/slint-run.sh <worktree> cargo test -p conrod-ui
#   scripts/slint-run.sh <worktree> cargo run -p conrod-ui -- --mock --page kit --snapshot out.png
#
# LD_LIBRARY_PATH is extended INSIDE the dev shell, so the shell's own library list (xkbcommon,
# wayland, vulkan) survives and the wgpu build output (libwebgpu_dawn.so) is found.
set -euo pipefail
wt=${1:?usage: slint-run.sh <worktree> <command...>}
shift
target=${SLINT_TARGET_DIR:-/mnt/nvme-1tb/code/src/photo/conrod/target/wt-ui}
exec nix develop "$wt" -c bash -c '
  export CARGO_TARGET_DIR="$0"
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
  export LD_LIBRARY_PATH="$CARGO_TARGET_DIR/debug/build${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  cd "$1"; shift
  exec "$@"
' "$target" "$wt" "$@"
