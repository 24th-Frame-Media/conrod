#!/usr/bin/env bash
# Run a command for the Slint port inside the dev shell.
#
#   scripts/slint-run.sh <worktree> cargo test -p conrod-ui
#   scripts/slint-run.sh <worktree> cargo run -p conrod-ui -- --mock --page kit --snapshot out.png
#
# Intermediate artifacts (deps, build scripts, test binaries) share one build dir across lanes,
# but each worktree gets its OWN final artifact dir, so `cargo run` / snapshots never execute
# another lane's `Conrod` binary.
#
# Cargo identifies a workspace crate without its checkout path, so two worktrees building
# `conrod-view` into one build dir overwrite each other's artifacts and a build can link against
# another lane's code. For `cargo` commands this script gives every workspace crate a
# per-worktree `codegen-units` value (a profile setting, so it is part of the unit's identity);
# third-party dependencies keep their shared identity and stay cached.
#
# LD_LIBRARY_PATH is extended INSIDE the dev shell so the shell's library list (xkbcommon,
# wayland, vulkan) survives and libwebgpu_dawn.so is found.
set -euo pipefail
wt=${1:?usage: slint-run.sh <worktree> <command...>}
shift
wt=$(cd "$wt" && pwd)
repo=${CONROD_REPO:-$(cd "$(dirname "$0")/.." && pwd)}
build=${SLINT_BUILD_DIR:-$repo/target/wt-ui}
out=${SLINT_TARGET_DIR:-$repo/target/out/$(basename "$wt")}

cmd=("$@")
if [[ ${cmd[0]:-} == cargo ]]; then
  units=$(( 16 + $(printf '%s' "$wt" | cksum | cut -d' ' -f1) % 200 ))
  extra=()
  for manifest in "$wt"/crates/*/Cargo.toml; do
    name=$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$manifest" | head -1)
    # opt-level 0 for our own crates: much faster to compile; dependencies keep their
    # optimised profile. Tests run a little slower, builds finish a lot sooner.
    [[ -n $name ]] && extra+=(--config "profile.dev.package.$name.codegen-units=$units" --config "profile.dev.package.$name.opt-level=0")
  done
  # conrod-vision's exposure test has a 40 ms budget calibrated for optimised
  # code; at opt-level 0 it measures ~110 ms on any core. Only that crate keeps
  # its optimised profile (the rest stay fast to compile).
  extra+=(--config "profile.dev.package.conrod-vision.opt-level=2")
  # `cargo xwin <sub>` takes the flags after the subcommand; plain cargo takes them first.
  if [[ ${cmd[1]:-} == xwin ]]; then
    cmd=(cargo xwin "${cmd[2]}" "${extra[@]}" "${cmd[@]:3}")
  else
    cmd=(cargo "${extra[@]}" "${cmd[@]:1}")
  fi
  # Rust builds are background work: lowest CPU priority, idle disk priority, so the
  # machine stays responsive for everything else.
  low=(nice -n 19)
  command -v ionice >/dev/null && low+=(ionice -c 3)
  cmd=("${low[@]}" "${cmd[@]}")
fi

exec nix develop "$wt" -c bash -c '
  export CARGO_BUILD_BUILD_DIR="$0"
  export CARGO_TARGET_DIR="$1"
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}"
  export LD_LIBRARY_PATH="$0/debug/build${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  cd "$2"; shift 2
  exec "$@"
' "$build" "$out" "$wt" "${cmd[@]}"
