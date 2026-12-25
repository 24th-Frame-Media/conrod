{
  description = "Conrod: cull, review and keyword your photographs";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";
  # Only for the dev shell: nixpkgs' rustc carries no std for
  # x86_64-pc-windows-msvc, and `cargo xwin check` needs it.
  # Pinned to a revision so the lock needs no GitHub API call (rate limits).
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay/d1fd66043cfadc7c1ab50a42772ca4db7a4aa2c0";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    { self, nixpkgs, rust-overlay }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      rustPkgs = import nixpkgs {
        inherit system;
        overlays = [ (import rust-overlay) ];
      };
      toolchain = (builtins.fromTOML (builtins.readFile ./rust-toolchain.toml)).toolchain;
      rust = rustPkgs.rust-bin.stable.${toolchain.channel}.default.override {
        targets = [
          "x86_64-unknown-linux-gnu"
          "x86_64-pc-windows-msvc"
        ];
        extensions = [
          "rust-src"
          "rustfmt"
          "clippy"
        ];
      };
      conrod = pkgs.callPackage ./nix/package.nix { src = self; };

      # Slint/femtovg/wgpu needs these at link time (pkg-config) and at run
      # time (LD_LIBRARY_PATH); see docs/dev/slint-env.md.
      slintLibs = with pkgs; [
        fontconfig
        freetype
        lcms2
        libxkbcommon
        wayland
        vulkan-loader
        libGL
        libx11
        libxcursor
        libxi
        libxrandr
        libxext
        libxrender
        libxcb
      ];
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        name = "conrod-slint";
        packages = [
          rust
        ]
        ++ (with pkgs; [
          pkg-config
          clang
          llvmPackages.libclang
          llvmPackages.llvm
          lld
          cargo-xwin
          openssl
          git
          python3
        ])
        ++ slintLibs;

        LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath slintLibs;

        shellHook = ''
          # NixOS keeps the GPU driver set in /run/opengl-driver; the loader
          # only finds it if its libs and ICD manifests are named explicitly.
          # nixpkgs mesa (llvmpipe) is the fallback when that path is absent.
          if [ -d /run/opengl-driver/lib ]; then
            case "''${LD_LIBRARY_PATH:-}" in
              /run/opengl-driver/lib:*) ;;
              *) export LD_LIBRARY_PATH="/run/opengl-driver/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" ;;
            esac
            for icd in /run/opengl-driver/share/vulkan/icd.d/*.json; do
              [ -e "$icd" ] || continue
              case "''${VK_DRIVER_FILES:-}" in
                *"$icd"*) ;;
                *) export VK_DRIVER_FILES="''${VK_DRIVER_FILES:+$VK_DRIVER_FILES:}$icd" ;;
              esac
            done
          else
            export VK_DRIVER_FILES="${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json"
          fi
        '';
      };

      packages.${system} = {
        inherit conrod;
        default = conrod;
      };

      nixosModules.default =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        {
          options.programs.conrod.enable = lib.mkEnableOption "Conrod, the photo culling app";
          config = lib.mkIf config.programs.conrod.enable {
            environment.systemPackages = [ self.packages.${pkgs.stdenv.hostPlatform.system}.conrod ];
          };
        };
    };
}
