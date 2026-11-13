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

    nixos-ai-tools-stale = {
      description = "Report a stale AI coding-tools profile";
      # Persistent timers can both catch up immediately after boot or resume.
      # Retry and wait for the updater before deciding that its state is stale.
      wants = [ "nixos-ai-tools-update.service" ];
      after = [ "nixos-ai-tools-update.service" ];
      serviceConfig = {
        Type = "oneshot";
        StateDirectory = stateDirectories;
        StateDirectoryMode = "0755";
        UMask = "0022";
        ExecStart = "${vendorAiTools.updater}/bin/ai-tools stale";
        TimeoutStartSec = "5min";
        TimeoutStopSec = "3min";
        KillMode = "mixed";
      };
    };
  };

  systemd.timers = {
    nixos-ai-tools-update = systemdLib.timer "Check official stable AI-tool releases every 15 minutes" {
      OnBootSec = "2m";
      OnCalendar = "*:0/15";
      AccuracySec = "1m";
      RandomizedDelaySec = "2m";
      Unit = "nixos-ai-tools-update.service";
    };

    nixos-ai-tools-stale = systemdLib.timer "Check whether AI coding-tool updates have gone stale" {
      OnCalendar = "hourly";
      AccuracySec = "1m";
      Unit = "nixos-ai-tools-stale.service";
    };
  };
}
