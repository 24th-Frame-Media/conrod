# Conrod, built from source. callPackage-able:
#   pkgs.callPackage ./nix/package.nix { }
#
# The Nix sandbox has no network, so the two things cargo/npm would download are
# fixed-output fetches: the frontend's npm tree, and the ONNX Runtime build that
# `ort` normally downloads (static libonnxruntime.a plus libwebgpu_dawn.so, the
# WebGPU provider that runs the models on any Vulkan GPU). nixpkgs' onnxruntime
# is not used: it has no WebGPU provider.
#
# The llama.cpp runtime (the decision model and the built-in vision model run in
# it) is the pinned official Ubuntu Vulkan build, patched with autoPatchelfHook:
# the ABI Conrod's FFI was written against, by construction. Pass
# `llama-cpp = pkgs.llama-cpp.override { vulkanSupport = true; }` to use nixpkgs'
# instead (its version must stay ABI-compatible with the pinned build).
#
# Installed layout: bin/{Conrod,conrod-cli} (wrapped), lib/conrod/ (runtime,
# libwebgpu_dawn.so), share/{applications,icons}. Conrod finds lib/conrod beside
# its executable; CONROD_RUNTIME_DIR, CONROD_EXIFTOOL and CONROD_BSDTAR are set
# in the wrapper as well. The ONNX models are not bundled (the weights are not in
# git); Conrod downloads them into ~/.conrod/models on first run.
{
  lib,
  stdenv,
  rustPlatform,
  buildNpmPackage,
  fetchurl,
  runCommand,
  autoPatchelfHook,
  pkg-config,
  wrapGAppsHook3,
  imagemagick,
  xz,
  openssl,
  webkitgtk_4_1,
  gtk3,
  libsoup_3,
  glib,
  glib-networking,
  cairo,
  pango,
  gdk-pixbuf,
  atk,
  harfbuzz,
  librsvg,
  libayatana-appindicator,
  xdotool,
  vulkan-loader,
  exiftool,
  libarchive,
  patchelf,
  llama-cpp ? null,
  src ? ../.,
}:
let
  workspace = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package;

  frontend = buildNpmPackage {
    pname = "conrod-frontend";
    inherit (workspace) version;
    src = lib.cleanSource ../frontend;
    npmDepsHash = "sha256-nXlUZAAxHqBa3dFihHWbCyriO/xkqHLYMrS5VZp1CGk=";
    installPhase = ''
      runHook preInstall
      cp -r dist $out
      runHook postInstall
    '';
  };

  # ort-sys 2.0.0-rc.13's pinned build for x86_64-linux with WebGPU (the hash is
  # of this archive: build/download/dist.tsv in the crate). Unpacked where ort
  # looks before it downloads: $XDG_CACHE_HOME/ort.pyke.io/dfbin/<triple>/<hash>.
  ortHash = "68406bc32de516ee8baeaa4c5f2de2bb0031269f19ce8b76d64988c0498b93be";
  # The archive is a raw LZMA2 stream (64 MiB dictionary) of a tar.
  ort = runCommand "ort-prebuilt-webgpu" { nativeBuildInputs = [ xz ]; } ''
    dir=$out/ort.pyke.io/dfbin/x86_64-unknown-linux-gnu/${ortHash}
    mkdir -p $dir
    xz -dc --format=raw --lzma2=dict=64MiB ${
      fetchurl {
        url = "https://cdn.pyke.io/0/pyke:ort-rs/ms@1.28.0/x86_64-unknown-linux-gnu+webgpu.tar.lzma2";
        sha256 = ortHash;
      }
    } | tar -x -C $dir
  '';

  llamaPrebuilt = stdenv.mkDerivation {
    pname = "llama-cpp-vulkan-prebuilt";
    version = "b12359";
    src = fetchurl {
      url = "https://github.com/ggml-org/llama.cpp/releases/download/b12359/llama-b12359-bin-ubuntu-vulkan-x64.tar.gz";
      sha256 = "19b60f00395a3f4954e46a5037695bc1d843404fc9d3124f82a612ecd8fbe9f0";
    };
    sourceRoot = "llama-b12359";
    nativeBuildInputs = [ autoPatchelfHook ];
    buildInputs = [
      stdenv.cc.cc.lib
      vulkan-loader
    ];
    installPhase = ''
      mkdir -p $out/lib/conrod
      cp -a lib*.so* llama-server $out/lib/conrod/
      rm -f $out/lib/conrod/libllama-{batched-bench,bench,cli,completion,fit-params,perplexity,quantize}-impl.so
    '';
    meta.license = lib.licenses.mit;
  };

  # nixpkgs' llama.cpp laid out the way Conrod looks for a runtime: libllama.so,
  # libggml*.so, libmtmd.so and llama-server in one folder.
  llamaFromNixpkgs = runCommand "llama-cpp-runtime" { } ''
    mkdir -p $out/lib/conrod
    for f in ${lib.getLib llama-cpp}/lib/*.so*; do ln -s $f $out/lib/conrod/; done
    ln -s ${llama-cpp}/bin/llama-server $out/lib/conrod/llama-server
  '';

  runtime = if llama-cpp == null then llamaPrebuilt else llamaFromNixpkgs;
in
rustPlatform.buildRustPackage {
  pname = "conrod";
  inherit (workspace) version;
  src = lib.cleanSourceWith {
    inherit src;
    filter =
      path: type:
      let
        base = baseNameOf path;
      in
      !(builtins.elem base [
        "dist"
        "target"
        "node_modules"
        ".git"
        ".bench"
      ])
      && lib.cleanSourceFilter path type;
  };

  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [
    "-p"
    "conrod-app"
    "-p"
    "conrod-cli"
  ];
  # The tests need the model weights.
  doCheck = false;

  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook3
    imagemagick
    patchelf
  ];
  buildInputs = [
    openssl
    webkitgtk_4_1
    gtk3
    libsoup_3
    glib
    glib-networking
    cairo
    pango
    gdk-pixbuf
    atk
    harfbuzz
    librsvg
    libayatana-appindicator
    xdotool
    vulkan-loader
  ];

  preBuild = ''
    mkdir -p frontend
    cp -r ${frontend} frontend/dist
    export XDG_CACHE_HOME=$TMPDIR/cache
    mkdir -p $XDG_CACHE_HOME
    cp -r ${ort}/ort.pyke.io $XDG_CACHE_HOME/
    chmod -R u+w $XDG_CACHE_HOME
  '';

  postInstall = ''
    mkdir -p $out/lib/conrod
    cp -a ${runtime}/lib/conrod/. $out/lib/conrod/
    cp -L ${ort}/ort.pyke.io/dfbin/x86_64-unknown-linux-gnu/${ortHash}/libwebgpu_dawn.so $out/lib/conrod/
    chmod u+w $out/lib/conrod/libwebgpu_dawn.so
    patchelf --set-rpath ${lib.makeLibraryPath [ stdenv.cc.cc.lib ]} $out/lib/conrod/libwebgpu_dawn.so

    install -Dm644 packaging/conrod.desktop $out/share/applications/conrod.desktop
    for s in 64 128 256 512; do
      mkdir -p $out/share/icons/hicolor/''${s}x$s/apps
      magick crates/conrod-app/icons/conrod.png -resize ''${s}x$s $out/share/icons/hicolor/''${s}x$s/apps/conrod.png
    done
  '';

  preFixup = ''
    gappsWrapperArgs+=(
      --set CONROD_RUNTIME_DIR $out/lib/conrod
      --set CONROD_EXIFTOOL ${exiftool}/bin/exiftool
      --set CONROD_BSDTAR ${libarchive}/bin/bsdtar
      --prefix PATH : ${lib.makeBinPath [ exiftool libarchive ]}
      --prefix LD_LIBRARY_PATH : ${
        lib.makeLibraryPath [
          vulkan-loader
          libayatana-appindicator
        ]
      }
    )
  '';

  meta = {
    description = "Cull, review and keyword your photographs";
    homepage = "https://github.com/24th-Frame-Media/conrod";
    license = lib.licenses.agpl3Only;
    platforms = [ "x86_64-linux" ];
    mainProgram = "Conrod";
  };
}
