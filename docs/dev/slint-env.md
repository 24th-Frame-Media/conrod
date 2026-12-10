# Slint development environment (squareeyes, NixOS)

The dev shell builds and runs the Slint app on this Linux host and cross-checks
the Windows target. The Windows-only gates still run on the laptop.

## Entering the shell

From the repository root, or from any worktree of it (the flake lives at the
root):

```sh
nix develop            # interactive
nix develop -c cargo … # one command
```

The first entry builds the Rust toolchain and fetches the dependency closure;
later entries are instant.

## Toolchain

```
rustc 1.100.1 (20ddd0171 2026-11-25)
cargo 1.100.1 (3acc79c0c 2026-11-05)
```

`rustc --print sysroot`'s `lib/rustlib` contains `x86_64-unknown-linux-gnu`
and `x86_64-pc-windows-msvc`, so `cargo xwin` has a std for both.

nixpkgs' `rustc` ships only the host std plus wasm, which is why `flake.nix`
takes the `rust-overlay` input (pinned to a revision, so locking needs no
GitHub API call) and uses `rust-bin.stable.latest.default` with
`targets = [ "x86_64-unknown-linux-gnu" "x86_64-pc-windows-msvc" ]` and
`extensions = [ "rust-src" "rustfmt" "clippy" ]`.

## Packages in the shell

`rust` (as above), then:

```
pkg-config clang llvmPackages.libclang llvmPackages.llvm lld cargo-xwin
openssl git python3
fontconfig freetype lcms2 libxkbcommon wayland vulkan-loader libGL
libx11 libxcursor libxi libxrandr libxext libxrender libxcb
```

`mesa` is referenced only as the Vulkan fallback (see below), not in `PATH`.
The GL/X11 libraries are the ones Slint's winit and femtovg backends link
against; `fontconfig`, `freetype`, `lcms2` and `libxkbcommon` are Slint's text,
colour and keyboard deps.

Environment:

- `LIBCLANG_PATH = ${llvmPackages.libclang.lib}/lib` (bindgen).
- `LD_LIBRARY_PATH` = the library list above, with `/run/opengl-driver/lib`
  prepended when it exists.
- `VK_DRIVER_FILES` = every ICD in `/run/opengl-driver/share/vulkan/icd.d`
  (RADV on this host), or nixpkgs mesa's `lvp_icd.x86_64.json` when that
  directory is absent.

Keep the package list small. A shell that also carried the old GTK/WebKit
stack made `NIX_CFLAGS_COMPILE` ~64 KB, and every `cc`/`rustc` link then failed
with `cannot execute cc1: posix_spawn: Argument list too long`. The current
shell is ~26 KB of flags / ~94 KB of environment and compiles normally. There
is no Node in the shell: the Slint app and the release scripts need none
(python3 runs the release tooling).

## Windows cross-check

```sh
CARGO_TARGET_DIR=/mnt/nvme-1tb/code/src/photo/conrod/target/wt-L00-env
mkdir -p "$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/debug/build/deps" \
         "$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/debug/build/examples"

nix develop -c env \
  CARGO_TARGET_DIR="$CARGO_TARGET_DIR" \
  CARGO_BUILD_JOBS=4 \
  cargo xwin check --target x86_64-pc-windows-msvc -p conrod-core

# same for -p conrod-engine
```

Results on 2026-12-08: `conrod-core` passes (21.3 s), `conrod-engine` passes
(1 m 22 s) after the `mkdir` above.

The `mkdir` is needed for `conrod-engine` only: `ort-sys` 2.0.0-rc.13
downloads its Windows DirectML prebuilt and then symlinks the DLL into
`debug/build`, `debug/build/examples` and `debug/build/deps`
(`build/dynamic_link.rs`). On Linux it assumes `deps` and `examples` already
exist and panics otherwise with

```
thread 'main' panicked at ort-sys-2.0.0-rc.13/build/dynamic_link.rs:45:66:
called `Result::unwrap()` on an `Err` value: Os { code: 2, kind: NotFound, … }
```

The DLLs and symlinks land in the ignored `target/` tree, so the workaround
leaves no repository changes.

`cargo-xwin` downloads the MSVC CRT/SDK into its own cache on first use
(≈ 1 min here) and needs `clang`, `llvm-lib`/`llvm-ar` and `lld-link`, all in
the shell.

## Smoke test

A throwaway crate under `target/hello` (never committed; `target/` is ignored)
with `slint = "1.19"` and features `renderer-femtovg-wgpu`, `unstable-wgpu-30`,
`unstable-winit-030`, `backend-winit`, plus `slint-build = "1.19"`:

```sh
nix develop -c env \
  CARGO_TARGET_DIR=/mnt/nvme-1tb/code/src/photo/conrod/target/wt-L00-env \
  cargo build --manifest-path /mnt/nvme-1tb/code/src/photo/conrod/target/hello/Cargo.toml

/mnt/nvme-1tb/code/src/photo/conrod/target/wt-L00-env/debug/slint-hello
```

`slint` resolves to 1.19.1. The window opens on the session (Wayland,
`WAYLAND_DISPLAY=wayland-1`, `DISPLAY=:0`) and a `slint::Timer`
(`TimerMode::SingleShot`, 1 s) calls `slint::quit_event_loop()`: the process
exits 0 after 1.5 s wall, with no stderr.

This host has a display, so the run above is a real render. A headless machine
would fail at window creation; that case was not exercised here, and
`xvfb-run` is not part of the shell.

## Gotchas found by the spike (L02)

- Pin `slint = "=1.19.0"` in any crate that uses the vendored femtovg:
  `vendor/i-slint-renderer-femtovg` is Slint 1.19.0 and Slint pins its renderer
  exactly, so a 1.19.1 resolution silently drops the `[patch.crates-io]`.
- The wgpu/dawn shared library is emitted into the target dir, not the Nix
  store, so test binaries need it on the loader path:
  `LD_LIBRARY_PATH=$CARGO_TARGET_DIR/debug/build:$LD_LIBRARY_PATH cargo test ...`.
  Without it: `error while loading shared libraries: libwebgpu_dawn.so`.
- `cargo xwin check` for `conrod-engine` needs
  `mkdir -p <target>/x86_64-pc-windows-msvc/debug/build/{deps,examples}`
  before the first run (upstream `ort-sys` bug).
