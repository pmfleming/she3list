self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.bar-daemon;
  idleConfig = "${config.xdg.configHome}/hypr/hypridle.conf";
  managedHypridle = self.lib.mkManagedHypridle config.services.hypridle.package;
  comeBack = import ./come-back.nix;
in
{
  options.services.bar-daemon = import ./session-options.nix {
    inherit lib;
    package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
  };
  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];
    assertions = lib.optional cfg.suspend.enable {
      assertion = config.services.hypridle.enable && config.services.hypridle.package != null;
      message = "services.bar-daemon.suspend requires Home Manager's hypridle service.";
    };
    systemd.user.services =
      (import ./session-services.nix { inherit lib cfg idleConfig; })
      // lib.optionalAttrs cfg.suspend.enable {
        hypridle = {
          Unit = comeBack.Unit;
          # Home Manager has a `RestartSec` of its own, 10 seconds.
          Service = lib.mapAttrs (_: lib.mkForce) comeBack.Service // {
            Type = lib.mkForce "notify";
            NotifyAccess = "main";
            TimeoutStartSec = "8s";
            ExecStart = lib.mkForce "${cfg.package}/bin/bar-daemon idle --config ${lib.escapeShellArg idleConfig} --hypridle ${managedHypridle}/bin/hypridle";
          };
        };
      };
  };
}
