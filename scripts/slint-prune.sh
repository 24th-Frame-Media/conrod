#!/usr/bin/env bash
# Free disk for the Slint port's parallel lanes: drop per-worktree build copies of the workspace
# crates that nothing has touched for 90 minutes, and the final-artifact dirs of worktrees that
# no longer exist. Third-party dependency artifacts are left alone.
set -euo pipefail
repo=${CONROD_REPO:-$(cd "$(dirname "$0")/.." && pwd)}
wts=${CONROD_WORKTREE_DIR:-$HOME/.local/share/opencode/worktree/db4bf7}
for build in "$repo/target/wt-ui" "$repo/target/wt-view"; do
  for crate in "$build"/debug/build/conrod-* "$build"/x86_64-pc-windows-msvc/debug/build/conrod-*; do
    [[ -d $crate ]] || continue
    for unit in "$crate"/*/; do
      [[ -d $unit ]] || continue
      # A unit is stale only when nothing inside it changed for 90 minutes (a directory's own
      # mtime stays old while a build rewrites the files in it).
      if [[ -z $(find "$unit" -mmin -90 -print -quit 2>/dev/null) ]]; then
        rm -rf "$unit"
      fi
    done
  done
done
for out in "$repo"/target/out/*/; do
  [[ -d $out ]] || continue
  name=$(basename "$out")
  if [[ $name == conrod ]]; then
    continue
  fi
  if [[ ! -d $wts/$name ]]; then
    rm -rf "$out"
  fi
done
df -h "$repo" | tail -1
