# Conrod on NixOS

`flake.nix` at the repo root builds Conrod from source (`nix/package.nix`) and
exports a NixOS module.

```sh
nix build .#conrod            # ./result/bin/{Conrod,conrod-cli}
./result/bin/conrod-cli selftest
```

The package carries its own llama.cpp Vulkan runtime (the pinned official build,
patched to run on NixOS) and ONNX Runtime with the WebGPU provider; ExifTool and
bsdtar come from nixpkgs. The ONNX models are not in the package (the weights
are not in git): Conrod downloads them to `~/.conrod/models` on first run, and
the GGUF models too (see "Hugging Face token" in the README).

## Using it from a NixOS flake

`main` holds 2.0, which is still a beta. To stay on the current version, use
`github:24th-Frame-Media/conrod/v1.0.7` as the input below.

Add the input and the module to the host's flake (the fleet config is
`~/.nixos-config`):

```nix
{
  inputs = {
    # upstream flake, or a local checkout
    conrod.url = "github:24th-Frame-Media/conrod";
    # or: conrod.url = "git+file:///path/to/conrod";
    # or: conrod.url = "path:/path/to/conrod";
    conrod.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, conrod, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        conrod.nixosModules.default
        { programs.conrod.enable = true; }
      ];
    };
  };
}
```

With a `path:` input the flake is copied from the working tree, uncommitted
files included. With `git+file:` only committed files are seen.

## The fleet layout (`modules/programs/<name>/`)

The fleet config passes `inputs` to its modules (see
`modules/programs/claude-desktop/default.nix`). Add the input above to
`~/.nixos-config/flake.nix`, copy
`packaging/nixos/modules/programs/conrod/default.nix` to
`~/.nixos-config/modules/programs/conrod/default.nix`, and import it the way the
other program modules are imported. Deploy as usual
(`deploy .#<host> --skip-checks`).

## Updating

`nix flake update conrod` in the fleet config picks up a new commit. There is
no frontend build to hash. When the `ort` crate version changes, update the
ONNX Runtime archive hash in `nix/package.nix` from `build/download/dist.tsv`
in the crate's source.
