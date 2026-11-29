{
  description = "Conrod: cull, review and keyword your photographs";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      conrod = pkgs.callPackage ./nix/package.nix { src = self; };
    in
    {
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
