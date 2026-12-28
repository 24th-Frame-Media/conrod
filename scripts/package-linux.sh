#!/usr/bin/env bash
# Builds Conrod and assembles the relocatable Linux tarball
#   dist/conrod-<version>-x86_64-linux.tar.zst
#
# Run it inside the dev shell:  nix develop --command bash scripts/package-linux.sh
# (needs cargo, patchelf, zstd, imagemagick, python3, tar).
#
# Layout (the tarball has one top folder, conrod-<version>-x86_64-linux/):
#   bin/Conrod, bin/conrod, bin/conrod-cli
#   lib/conrod/   llama.cpp Vulkan runtime (libllama.so ..., llama-server),
#                 libwebgpu_dawn.so (ONNX Runtime's WebGPU provider), models/
#   share/applications/conrod.desktop, share/icons/hicolor/*/apps/conrod.png
#   share/licenses/conrod/
# The binaries get an $ORIGIN-relative rpath and the standard glibc loader, so
# they run on generic distros. glibc, the X/Wayland libraries Slint needs and
# the Vulkan loader are not bundled: the distro supplies them (the build
# host's glibc sets the minimum).
#
# Environment:
#   CONROD_MODELS_SRC   folder with the ONNX models to bundle (default ~/.conrod/models)
#   LLAMA_ARCHIVE       a local llama-b*-bin-ubuntu-vulkan-x64.tar.gz (default: downloaded
#                       and checked against scripts/assets.json)
#   OUT_DIR             where the tarball goes (default <repo>/dist)
#   SKIP_BUILD=1        reuse the binaries already in CARGO_TARGET_DIR
#   CONROD_CARGO_METADATA  target-specific locked cargo metadata JSON (required with SKIP_BUILD=1)
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
target=${CARGO_TARGET_DIR:-$root/target}
out=${OUT_DIR:-$root/dist}
models_src=${CONROD_MODELS_SRC:-$HOME/.conrod/models}
version=$(awk '/^\[workspace.package\]/{p=1;next} p&&/^version/{gsub(/"/,"",$3);print $3;exit}' Cargo.toml)
name=conrod-$version-x86_64-linux
stage=$out/stage/$name

if [ -z "${SKIP_BUILD:-}" ]; then
  cargo build --release --locked -p conrod-ui -p conrod-cli
fi
for f in Conrod conrod-cli; do
  [ -e "$target/release/$f" ] || { echo "missing $target/release/$f" >&2; exit 1; }
done
# ort-sys leaves its library in release/ or, from Cargo 1.90 on, release/build/.
webgpu=
for d in "$target/release/build" "$target/release"; do
  [ ! -e "$d/libwebgpu_dawn.so" ] || { webgpu=$(readlink -f "$d/libwebgpu_dawn.so"); break; }
done
[ -n "$webgpu" ] || { echo "no libwebgpu_dawn.so under $target/release" >&2; exit 1; }

rm -rf "$stage"
mkdir -p "$stage"/{bin,lib/conrod/models,share/applications,share/licenses/conrod}

for exe in Conrod conrod-cli; do
  install -m755 "$target/release/$exe" "$stage/bin/$exe"
  strip --strip-unneeded "$stage/bin/$exe"
  patchelf --set-interpreter /lib64/ld-linux-x86-64.so.2 \
           --set-rpath '$ORIGIN/../lib/conrod' "$stage/bin/$exe"
done
install -m755 "$webgpu" "$stage/lib/conrod/libwebgpu_dawn.so"
patchelf --set-rpath '$ORIGIN' "$stage/lib/conrod/libwebgpu_dawn.so"

# llama.cpp runtime: the pinned official Ubuntu Vulkan build, minus the CLI tools.
read -r llama_name llama_sha < <(python3 - <<'PY'
import json
a = [x for x in json.load(open("scripts/assets.json", encoding="utf-8-sig"))["assets"]
     if x.get("os") == "linux" and x["dest"] == "decider-runtime"][0]
print(a["name"], a["sha256"])
PY
)
archive=${LLAMA_ARCHIVE:-}
if [ -z "$archive" ]; then
  cache=${XDG_CACHE_HOME:-$HOME/.cache}/conrod-package
  mkdir -p "$cache"
  archive=$cache/$llama_name
  if ! { [ -f "$archive" ] && echo "$llama_sha  $archive" | sha256sum -c --quiet; }; then
    url=$(python3 - <<'PY'
import json
a = [x for x in json.load(open("scripts/assets.json", encoding="utf-8-sig"))["assets"]
     if x.get("os") == "linux" and x["dest"] == "decider-runtime"][0]
print(a["sources"][0])
PY
)
    curl -fsSL --retry 3 -o "$archive" "$url"
  fi
fi
echo "$llama_sha  $archive" | sha256sum -c --quiet
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$archive" -C "$tmp" --strip-components=1
cp -a "$tmp"/lib*.so* "$tmp"/llama-server "$stage/lib/conrod/"
rm -f "$stage"/lib/conrod/libllama-{batched-bench,bench,cli,completion,fit-params,perplexity,quantize}-impl.so
install -m644 "$tmp/LICENSE" "$stage/share/licenses/conrod/LICENSE.llama.cpp"

# Bundled ONNX models: every pinned, non-optional model in the manifest.
python3 - "$models_src" "$stage/lib/conrod/models" <<'PY'
import json, os, shutil, sys
src, dst = sys.argv[1:]
missing = []
for a in json.load(open("scripts/assets.json", encoding="utf-8-sig"))["assets"]:
    if a["dest"] != "models" or a.get("optional") or set(a["sha256"]) == {"0"}:
        continue
    p = os.path.join(src, a["name"])
    if os.path.isfile(p):
        shutil.copyfile(p, os.path.join(dst, a["name"]))
    else:
        missing.append(a["name"])
if missing and not os.environ.get("ALLOW_MISSING_MODELS"):
    sys.exit("models missing from %s: %s (ALLOW_MISSING_MODELS=1 to skip)" % (src, ", ".join(missing)))
PY

# Desktop entry and icons.
if command -v magick >/dev/null; then magick=(magick); else magick=(convert); fi
ln -s Conrod "$stage/bin/conrod"
install -m644 packaging/conrod.desktop "$stage/share/applications/conrod.desktop"
for s in 16 32 48 64 128 256 512; do
  d=$stage/share/icons/hicolor/${s}x${s}/apps
  mkdir -p "$d"
  "${magick[@]}" crates/conrod-ui/icons/conrod.png -resize ${s}x${s} "$d/conrod.png"
done
install -m644 LICENSE "$stage/share/licenses/conrod/LICENSE"
install -m644 NOTICE "$stage/share/licenses/conrod/NOTICE"
install -m644 crates/conrod-ui/ui/icons/LICENSE "$stage/share/licenses/conrod/LICENSE.lucide-icons"
cp -a vendor/i-slint-renderer-femtovg/LICENSES "$stage/share/licenses/conrod/LICENSES.i-slint-renderer-femtovg"
# Third-party Rust notices from locked cargo metadata. No fallback: a real
# build generates the metadata for its target here (network allowed, so
# cargo can fetch anything the resolution still needs); SKIP_BUILD=1
# callers (Flatpak staging, the stand-in smoke check) must pass
# CONROD_CARGO_METADATA naming a metadata file made the same way.
notices_out="$stage/share/licenses/conrod/THIRD-PARTY-NOTICES.txt"
own_meta=
if [ -n "${CONROD_CARGO_METADATA:-}" ]; then
  meta=$CONROD_CARGO_METADATA
elif [ -n "${SKIP_BUILD:-}" ]; then
  echo "error: CONROD_CARGO_METADATA must name locked cargo metadata when SKIP_BUILD=1" >&2
  exit 1
else
  own_meta=$(mktemp)
  meta=$own_meta
  host=$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')
  cargo metadata --locked --format-version 1 --filter-platform "$host" > "$meta"
fi
python3 scripts/gen-third-party-notices.py --metadata "$meta" --out "$notices_out"
if [ -n "$own_meta" ]; then rm -f "$own_meta"; fi

mkdir -p "$out"
tarball=$out/$name.tar.zst
tar --sort=name --owner=0 --group=0 --numeric-owner -C "$out/stage" -cf - "$name" \
  | zstd -19 -T0 -q -f -o "$tarball"
( cd "$out" && sha256sum "$name.tar.zst" > "$name.tar.zst.sha256" )
ls -l "$tarball"
cat "$out/$name.tar.zst.sha256"
