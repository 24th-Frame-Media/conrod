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

Add the input and the module to the host's flake (the fleet config is
`~/.nixos-config`):

```nix
{
  inputs = {
    # a local checkout of this branch
    conrod.url = "git+file:///mnt/nvme-1tb/code/src/photo/conrod?ref=wt/linux";
    # or: conrod.url = "path:/mnt/nvme-1tb/code/worktrees/conrod-wt/linux";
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

`nix flake update conrod` in the fleet config picks up a new commit. When
`frontend/package-lock.json` changes, update `npmDepsHash` in `nix/package.nix`
(`nix run nixpkgs#prefetch-npm-deps -- frontend/package-lock.json`). When the
`ort` crate version changes, update the ONNX Runtime archive hash there from
`build/download/dist.tsv` in the crate's source.
