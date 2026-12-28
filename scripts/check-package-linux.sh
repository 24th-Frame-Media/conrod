#!/usr/bin/env bash
# Runs scripts/package-linux.sh around stand-in binaries: tiny gcc builds in
# place of Conrod and conrod-cli, and libwebgpu_dawn.so where Cargo 1.90+
# leaves it (release/build/), the one place the packaging script must find.
# Then checks the staged tree and the tarball: the library lookup, exactly
# one desktop file whose Exec resolves and whose Icon exists, the icons and
# licences, and the $ORIGIN rpaths. The Flatpak inputs are linted without a
# full build: both desktop files, the AppStream metadata, and the manifest
# (parsed with flatpak-builder --show-manifest).
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
target=${CARGO_TARGET_DIR:-$root/target}
out=${OUT_DIR:-$root/dist}
version=$(awk '/^\[workspace.package\]/{p=1;next} p&&/^version/{gsub(/"/,"",$3);print $3;exit}' Cargo.toml)
name=conrod-$version-x86_64-linux
stage=$out/stage/$name
die() { echo "FAIL: $*" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$target/release/build"
printf 'int main(void) { return 0; }\n' > "$tmp/stub.c"
printf 'void conrod_stub(void) {}\n' > "$tmp/stub-lib.c"
gcc -O2 -o "$target/release/Conrod" "$tmp/stub.c"
gcc -O2 -o "$target/release/conrod-cli" "$tmp/stub.c"
gcc -shared -fPIC -o "$target/release/build/libwebgpu_dawn.so" "$tmp/stub-lib.c"

echo "== run scripts/package-linux.sh with the stand-ins"
# Isolated metadata fixture: one real crate (the vendored femtovg renderer)
# so the smoke check exercises the notices generator end to end and can
# assert its real notice text lands in the staged file.
python3 - "$root" "$tmp/metadata.json" <<'PY'
import json, sys, tomllib
root, out = sys.argv[1], sys.argv[2]
lock = tomllib.load(open(f"{root}/Cargo.lock", "rb"))
ver = next(str(p["version"]) for p in lock["package"]
           if p["name"] == "i-slint-renderer-femtovg")
meta = {
    "workspace_members": [],
    "packages": [{
        "id": f"i-slint-renderer-femtovg {ver}",
        "name": "i-slint-renderer-femtovg",
        "version": ver,
        "license": "GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0",
        "license_file": None,
        "manifest_path": f"{root}/vendor/i-slint-renderer-femtovg/Cargo.toml",
    }],
}
json.dump(meta, open(out, "w"))
PY
SKIP_BUILD=1 ALLOW_MISSING_MODELS=1 CONROD_MODELS_SRC=/nonexistent \
  CONROD_CARGO_METADATA=$tmp/metadata.json \
  bash scripts/package-linux.sh

echo "== check the staged tree"
[ -d "$stage" ] || die "no staged tree at $stage"
desktops=$(find "$stage" -name '*.desktop' | wc -l)
[ "$desktops" = 1 ] || die "expected exactly one .desktop file in $stage, found $desktops: $(find "$stage" -name '*.desktop')"
desktop=$stage/share/applications/conrod.desktop
if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "$desktop" || die "desktop-file-validate failed on $desktop"
fi
exec_line=$(sed -n 's/^Exec=//p' "$desktop" | head -1)
exe=${exec_line%% *}
[ -n "$exe" ] || die "no Exec in $desktop"
[ -x "$stage/bin/$exe" ] || die "Exec=$exe does not resolve to an executable in $stage/bin"
icon=$(sed -n 's/^Icon=//p' "$desktop" | head -1)
[ -n "$icon" ] || die "no Icon in $desktop"
for s in 16 32 48 64 128 256 512; do
  f=$stage/share/icons/hicolor/${s}x${s}/apps/$icon.png
  [ -f "$f" ] || die "missing icon $f"
done
png=$(head -c 8 "$stage/share/icons/hicolor/512x512/apps/$icon.png" | od -An -tx1 | tr -d ' \n')
[ "$png" = 89504e470d0a1a0a ] || die "512px icon is not a PNG"

for f in bin/Conrod bin/conrod bin/conrod-cli \
         lib/conrod/libwebgpu_dawn.so lib/conrod/llama-server \
         share/licenses/conrod/LICENSE share/licenses/conrod/NOTICE \
         share/licenses/conrod/LICENSE.llama.cpp \
         share/licenses/conrod/LICENSE.lucide-icons \
         share/licenses/conrod/LICENSES.i-slint-renderer-femtovg/GPL-3.0-only.txt \
         share/licenses/conrod/THIRD-PARTY-NOTICES.txt; do
  [ -e "$stage/$f" ] || die "missing $f in the staged tree"
done
ls "$stage"/lib/conrod/libllama.so* >/dev/null 2>&1 || die "no libllama.so in lib/conrod"
grep -q "i-slint-renderer-femtovg" "$stage/share/licenses/conrod/THIRD-PARTY-NOTICES.txt" \
  || die "THIRD-PARTY-NOTICES.txt does not index the vendored femtovg renderer"
grep -q "Royalty-free Desktop, Mobile, and Web Applications License" \
  "$stage/share/licenses/conrod/THIRD-PARTY-NOTICES.txt" \
  || die "THIRD-PARTY-NOTICES.txt does not carry the femtovg renderer real notice text"
for component in "ONNX Runtime 1.28.0" "ExifTool 13.58" "ExifTool 13.64" "Perl 5.44.0"; do
  grep -q "$component" "$stage/share/licenses/conrod/THIRD-PARTY-NOTICES.txt" \
    || die "THIRD-PARTY-NOTICES.txt is missing runtime component: $component"
done
grep -q "Copyright 2017-2023 The Dawn & Tint Authors" \
  "$stage/share/licenses/conrod/THIRD-PARTY-NOTICES.txt" \
  || die "THIRD-PARTY-NOTICES.txt is missing the Dawn licence text"
rpath=$(patchelf --print-rpath "$stage/bin/Conrod")
case "$rpath" in
  *'$ORIGIN/../lib/conrod'*) ;;
  *) die "bin/Conrod rpath is '$rpath', expected \$ORIGIN/../lib/conrod" ;;
esac

echo "== check the tarball"
tarball=$out/$name.tar.zst
[ -f "$tarball" ] || die "no tarball at $tarball"
(cd "$out" && sha256sum -c --quiet "$name.tar.zst.sha256") || die "tarball checksum mismatch"
listing=$(tar -I zstd -tf "$tarball")
tar_desktops=$(grep -c '\.desktop$' <<<"$listing" || true)
[ "$tar_desktops" = 1 ] || die "expected exactly one .desktop in the tarball, found $tar_desktops"
grep -q "^$name/lib/conrod/libwebgpu_dawn.so$" <<<"$listing" \
  || die "libwebgpu_dawn.so missing from the tarball"

echo "== lint the Flatpak inputs"
app_id=com.kapsikkum.Conrod
if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "packaging/flatpak/$app_id.desktop" \
    || die "desktop-file-validate failed on the Flatpak desktop file"
fi
if command -v appstreamcli >/dev/null; then
  appstreamcli validate --no-net "packaging/flatpak/$app_id.metainfo.xml" \
    || die "appstreamcli validate failed on the metainfo"
else
  echo "appstreamcli not available, skipping metainfo validation"
fi
xid=$(sed -n 's:.*<id>\([^<]*\)</id>.*:\1:p' "packaging/flatpak/$app_id.metainfo.xml" | head -1)
[ "$xid" = "$app_id" ] || die "metainfo id is '$xid', expected $app_id"
if command -v flatpak-builder >/dev/null; then
  flatpak-builder --show-manifest "packaging/flatpak/$app_id.yml" > "$tmp/manifest.json" \
    || die "flatpak-builder could not parse the manifest"
  python3 - "$tmp/manifest.json" "$app_id" <<'PY'
import json, sys
m = json.load(open(sys.argv[1]))
app_id = sys.argv[2]
def die(msg):
    print("FAIL: " + msg, file=sys.stderr)
    sys.exit(1)
mid = m.get("id") or m.get("app-id")
if mid != app_id:
    die(f"manifest app-id is {mid!r}, expected {app_id!r}")
if m.get("command") != "conrod":
    die(f"manifest command is {m.get('command')!r}, expected 'conrod'")
for mod in m.get("modules", []):
    if mod.get("name") != "conrod":
        continue
    cmds = mod.get("build-commands", [])
    installs = [c for c in cmds if "share/applications" in c]
    if len(installs) != 1:
        die(f"conrod module installs {len(installs)} desktop files, expected exactly one")
    if any("ln -s Conrod /app/bin/conrod" in c for c in cmds):
        die("conrod module recreates bin/conrod, which the staged tree already has")
    if not any(c.startswith("cp -a bin lib") for c in cmds):
        die("conrod module does not copy the staged bin/ and lib/")
    if not any("share/licenses/conrod" in c for c in cmds):
        die("conrod module does not copy the staged licences")
PY
else
  echo "flatpak-builder not available, skipping manifest parse"
fi

echo "== shell syntax and shellcheck (errors only)"
for s in scripts/package-linux.sh scripts/check-package-linux.sh packaging/flatpak/build.sh; do
  bash -n "$s" || die "bash -n failed on $s"
done
if command -v shellcheck >/dev/null; then
  shellcheck --severity=error \
    scripts/package-linux.sh scripts/check-package-linux.sh packaging/flatpak/build.sh \
    || die "shellcheck (errors) failed"
fi

echo "linux package check passed (version $version)"
