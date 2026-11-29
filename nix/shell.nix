# Linux (NixOS) dev shell for Conrod: Rust workspace, Tauri 2 app, llama.cpp
# runtime build (Vulkan) and the frontend. Enter with:
#   nix-shell nix/shell.nix
# Everything is project-local; nothing is installed system-wide.
{ pkgs ? import <nixpkgs> { } }:
let
  libs = with pkgs; [
    webkitgtk_4_1 gtk3 libsoup_3 glib cairo pango gdk-pixbuf atk harfbuzz
    librsvg openssl zlib libayatana-appindicator xdotool
    vulkan-loader stdenv.cc.cc.lib
  ];
in
pkgs.mkShell {
  packages = with pkgs; [
    cargo rustc clippy rustfmt pkg-config gcc gnumake cmake ninja git python3
    nodejs wrapGAppsHook3 vulkan-headers shaderc spirv-tools glslang
    vulkan-tools xvfb-run exiftool libarchive patchelf zstd imagemagick
  ];
  buildInputs = libs ++ [ pkgs.glib-networking ];
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libs;
  # RADV only, so lavapipe never gets picked for the decider.
  VK_DRIVER_FILES = "/run/opengl-driver/share/vulkan/icd.d/radeon_icd.x86_64.json";
  GIO_MODULE_DIR = "${pkgs.glib-networking}/lib/gio/modules";
  shellHook = ''
    export XDG_DATA_DIRS="$GSETTINGS_SCHEMAS_PATH:$XDG_DATA_DIRS"
    export CARGO_BUILD_JOBS=''${CARGO_BUILD_JOBS:-6}
  '';
}
