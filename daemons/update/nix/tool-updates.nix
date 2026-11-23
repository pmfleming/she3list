{ vendorAiTools, ... }:

let
  systemdLib = import ./systemd.nix;
  stateDirectories = [
    "nixos-ai-tools"
    "nixos-delayed-updates-v2"
  ];
in
{
  environment.systemPackages = [ vendorAiTools.updater ];

  # No timers: the daily update check (system-updates.nix) runs `ai-tools check`,
  # which observes provider releases and never builds or activates a tool.
  # The panel changes tools through Update. Root can also start this unit.
  systemd.services = {
    nixos-ai-tools-update =
      systemdLib.nixBuildService {
        ExecStart = "${vendorAiTools.updater}/bin/ai-tools update";
        StateDirectory = stateDirectories;
        TimeoutStartSec = "50min";
      }
      // {
        description = "Check official AI releases and independently activate checked tools";
      };

    # Started on request ("check-ai-tools", see session-module.nix).
    nixos-ai-tools-check =
      systemdLib.nixBuildService {
        ExecStart = "${vendorAiTools.updater}/bin/ai-tools check";
        StateDirectory = stateDirectories;
        TimeoutStartSec = "10min";
      }
      // {
        description = "Check official AI-tool releases without building or activating";
      };

  };
}
