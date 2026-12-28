#!/usr/bin/env bash
# Builds the Conrod Flatpak bundle and the Linux tarball from one compile:
#   dist/Conrod-<version>-x86_64.flatpak
#   dist/conrod-<version>-x86_64-linux.tar.zst
#
# 1. Compiles Conrod and conrod-cli inside the org.gnome.Sdk//51 container with
#    the rust-stable SDK extension. The binaries then link exactly the glibc
#    and X/Wayland libraries that org.gnome.Platform//51 ships, whatever
#    the host is (Ubuntu in CI, NixOS here).
# 2. scripts/package-linux.sh (SKIP_BUILD=1) stages bin/, lib/conrod (the
#    pinned llama.cpp Vulkan runtime and libwebgpu_dawn.so), icons and
#    licences, and writes the tarball. The tarball needs glibc 2.44 or newer.
# 3. flatpak-builder packages that staged tree with the desktop file and the
#    AppStream metadata (packaging/flatpak/com.kapsikkum.Conrod.yml), exports
#    it to a local repo (branch "stable") and writes the single-file bundle.
#
# Needs flatpak, flatpak-builder, appstream (appstreamcli) and what
# package-linux.sh needs (patchelf, zstd, imagemagick, python3, curl).
#
# Environment:
#   CARGO_TARGET_DIR   cargo's target folder (default <repo>/target)
#   CARGO_HOME         cargo's registry and git cache (default ~/.cargo)
#   FLATPAK_WORK       flatpak-builder's build dir, state dir and repo
#                      (default <repo>/dist/flatpak-work)
#   SKIP_COMPILE=1     reuse the binaries already in CARGO_TARGET_DIR
#   CARGO_BUILD_JOBS   passed through to cargo
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
app_id=com.kapsikkum.Conrod
gnome=51
fdo=26.08
target=${CARGO_TARGET_DIR:-$root/target}
cargo_home=${CARGO_HOME:-$HOME/.cargo}
work=${FLATPAK_WORK:-$root/dist/flatpak-work}
version=$(awk '/^\[workspace.package\]/{p=1;next} p&&/^version/{gsub(/"/,"",$3);print $3;exit}' Cargo.toml)
bundle=dist/Conrod-$version-x86_64.flatpak

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user --noninteractive flathub \
  org.gnome.Platform//$gnome org.gnome.Sdk//$gnome \
  org.freedesktop.Sdk.Extension.rust-stable//$fdo

if [ -z "${SKIP_COMPILE:-}" ]; then
  mkdir -p "$target" "$cargo_home"
  flatpak run --user --share=network --cwd="$root" \
    --filesystem="$root" --filesystem="$target" --filesystem="$cargo_home" \
    --env=CARGO_HOME="$cargo_home" --env=CARGO_TARGET_DIR="$target" \
    --env=ORT_CACHE_DIR="$target/ort-cache" \
    --env=LD_LIBRARY_PATH="$target/release:$target/release/deps" \
    ${CARGO_BUILD_JOBS:+--env=CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS} \
    --command=bash org.gnome.Sdk//$gnome -euc '
      . /usr/lib/sdk/rust-stable/enable.sh
      cargo build --release --locked -p conrod-ui
      cargo build --release --locked -p conrod-cli'
fi

# Locked cargo metadata for the host target inside the SDK (also when
# SKIP_COMPILE reuses an existing SDK install), exposed to the packaging
# script by explicit path. package-linux.sh has no fallback without it.
metadata_file=$root/dist/cargo-metadata.json
mkdir -p "$(dirname "$metadata_file")"
flatpak run --user --share=network --cwd="$root" \
  --filesystem="$root" --filesystem="$target" --filesystem="$cargo_home" \
  --env=CARGO_HOME="$cargo_home" --env=CARGO_TARGET_DIR="$target" \
  --command=bash org.gnome.Sdk//$gnome -euc '
    . /usr/lib/sdk/rust-stable/enable.sh
    host=$(rustc -vV | sed -n "s/^host: //p" | tr -d "\\r")
    cargo metadata --locked --format-version 1 --filter-platform "$host" > dist/cargo-metadata.json'

# Stage with the tarball script, models left out: Conrod downloads and
# verifies them on first run, as the Windows build does.
CARGO_TARGET_DIR=$target SKIP_BUILD=1 ALLOW_MISSING_MODELS=1 \
  CONROD_CARGO_METADATA=$metadata_file \
  CONROD_MODELS_SRC=/nonexistent bash scripts/package-linux.sh
stage=dist/stage/conrod-$version-x86_64-linux

src=dist/flatpak-src
rm -rf "$src"
cp -a "$stage" "$src"
rmdir "$src/lib/conrod/models" 2>/dev/null || true
cp packaging/flatpak/$app_id.desktop "$src/"
# The metainfo lists past releases; a release not in it yet gets today's date.
python3 - packaging/flatpak/$app_id.metainfo.xml "$src/$app_id.metainfo.xml" "$version" <<'PY'
import datetime, sys
src, dst, version = sys.argv[1:]
text = open(src, encoding="utf-8").read()
if f'<release version="{version}"' not in text:
    today = datetime.date.today().isoformat()
    text = text.replace("<releases>", f'<releases>\n    <release version="{version}" date="{today}" />', 1)
open(dst, "w", encoding="utf-8").write(text)
PY
appstreamcli validate --no-net --explain "$src/$app_id.metainfo.xml"
if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "$src/$app_id.desktop"
fi

mkdir -p "$work"
flatpak-builder --user --force-clean --disable-rofiles-fuse \
  --default-branch=stable \
  --state-dir="$work/state" --repo="$work/repo" \
  "$work/build" packaging/flatpak/$app_id.yml
flatpak build-bundle "$work/repo" "$bundle" $app_id stable \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo
ls -l "$bundle"
