# Drop-in for ~/.nixos-config/modules/programs/conrod/default.nix.
# Needs the flake input from packaging/nixos/README.md (inputs.conrod).
{ inputs, ... }:
{
  imports = [ inputs.conrod.nixosModules.default ];
  programs.conrod.enable = true;
}
