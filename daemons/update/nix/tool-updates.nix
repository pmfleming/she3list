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
  # Tools change only when the owner asks: Update, Retry, or this unit by hand.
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

    # Started on request ("check-ai-tools", see session-module.nix polkit rule).
    nixos-ai-tools-check =
      systemdLib.nixBuildService {
        ExecStart = "${vendorAiTools.updater}/bin/ai-tools check";
        StateDirectory = stateDirectories;
        TimeoutStartSec = "10min";
      }
      // {
        description = "Check official AI-tool releases without building or activating";
      };

    # Started on request from the update session (see session-module.nix polkit
    # rule). `ai-tools retry` validates the tool, refuses held tools, clears the
    # recorded build failure and then runs the ordinary checked update.
    "nixos-ai-tools-retry@" =
      systemdLib.nixBuildService {
        ExecStart = "${vendorAiTools.updater}/bin/ai-tools retry %i";
        StateDirectory = stateDirectories;
        TimeoutStartSec = "50min";
      }
      // {
        description = "Retry a failed AI coding-tool update for %i";
      };
  };
}
