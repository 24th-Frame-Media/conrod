#!/usr/bin/env bash
# Free disk for the Slint port's parallel lanes: drop per-worktree build copies of the workspace
# crates that nothing has touched for 90 minutes, and the final-artifact dirs of worktrees that
# no longer exist. Third-party dependency artifacts are left alone.
set -uo pipefail
repo=/mnt/nvme-1tb/code/src/photo/conrod
wts=$HOME/.local/share/opencode/worktree/db4bf7
for build in "$repo/target/wt-ui" "$repo/target/wt-view"; do
  for crate in "$build"/debug/build/conrod-* "$build"/x86_64-pc-windows-msvc/debug/build/conrod-*; do
    [[ -d $crate ]] && find "$crate" -mindepth 1 -maxdepth 1 -type d -mmin +90 -exec rm -rf {} +
  done
done
for out in "$repo"/target/out/*/; do
  name=$(basename "$out")
  [[ $name == conrod ]] && continue
  [[ -d $wts/$name ]] || rm -rf "$out"
done
df -h /mnt/nvme-1tb | tail -1
