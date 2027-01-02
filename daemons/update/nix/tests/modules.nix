# What the module makes of two configurations. Only evaluated: no virtual machine is started.
{
  self,
  pkgs,
  nixpkgs,
  system,
}:
let
  inherit (nixpkgs) lib;
  evaluate =
    configuration:
    (lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.session
        {
          services.update-daemon = {
            enable = true;
            # None of its programs is run here.
            package = pkgs.emptyDirectory;
          };
        }
        configuration
      ];
    }).config;
  build = "nixos-update-build.service";
  text = config: name: config.systemd.units.${name}.text;
  as-it-is = evaluate { };
  without = evaluate { services.upower.enable = false; };
in
assert as-it-is.services.upower.enable;
# When it has started, and not at each attempt: that would be a line of `Wants=`.
assert lib.hasInfix "ExecStartPost=-+" (text as-it-is "upower.service");
assert lib.hasInfix "start --no-block ${build}" (text as-it-is "upower.service");
assert !(lib.hasInfix "Wants=${build}" (text as-it-is "upower.service"));
assert as-it-is.systemd.units.${build}.wantedBy == [ ];
# The module makes no half a unit of a UPower that is off, and builds all the same.
assert !without.services.upower.enable;
assert !(without.systemd.units ? "upower.service");
assert lib.hasInfix "update-worker build-pending" (text without build);
assert text without build == text as-it-is build;
pkgs.runCommand "update-modules" { } "touch $out"
