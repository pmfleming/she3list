{ updateWorker, ... }:

let
  systemdLib = import ./systemd.nix;
  mkService =
    description: command:
    systemdLib.nixBuildService {
      ExecStart = "${updateWorker}/bin/update-worker ${command}";
      StateDirectory = "nixos-delayed-updates-v2";
      TimeoutStartSec = "6h";
    }
    // {
      inherit description;
    };
  onACPower = service: service // { unitConfig.ConditionACPower = true; };
in
{
  # Rebuild invokes approval directly to pass its private source manifest. The
  # updater still owns serialization of approval metadata through its state lock.
  system.build.delayedNixosUpdate = updateWorker;
  environment.systemPackages = [ updateWorker ];

  systemd = {
    sockets.nixos-package-policy = {
      wantedBy = [ "sockets.target" ];
      socketConfig = { ListenStream = "/run/nixos-package-policy.sock"; SocketMode = "0660"; SocketGroup = "wheel"; Accept = true; MaxConnections = 4; };
    };
    sockets.nixos-update-observations = {
      description = "Public update observation reader";
      wantedBy = [ "sockets.target" ];
      socketConfig = {
        ListenStream = "/run/nixos-update-observations.sock";
        SocketMode = "0666";
        Accept = true;
        MaxConnections = 8;
        Backlog = 8;
        RemoveOnStop = true;
      };
    };
    services = {
      "nixos-package-policy@" = {
        description = "Validated package policy request";
        serviceConfig = {
          ExecStart = "${updateWorker}/bin/update-worker policy-service";
          StandardInput = "socket";
          StandardOutput = "inherit";
          StandardError = "journal";
          RuntimeMaxSec = "3s";
          StateDirectory = [ "nixos-delayed-updates-v2" "nixos-ai-tools" ];
          NoNewPrivileges = true;
          ProtectSystem = "strict";
          ProtectHome = "read-only";
          PrivateTmp = true;
          RestrictAddressFamilies = [ "AF_UNIX" ];
        };
      };
      nixos-package-availability = mkService "Observe package versions independently of rebuild approval" "check-packages";
      "nixos-update-observations@" = {
        description = "Read public update observations for one local connection";
        serviceConfig = {
          Type = "exec";
          ExecStart = "${updateWorker}/bin/update-observation-reader";
          StandardInput = "socket";
          StandardOutput = "inherit";
          StandardError = "journal";
          RuntimeMaxSec = "3s";
          TimeoutStopSec = "1s";
          MemoryMax = "256M";
          TasksMax = 16;
          UMask = "0022";
          NoNewPrivileges = true;
          CapabilityBoundingSet = "";
          PrivateTmp = true;
          PrivateDevices = true;
          PrivateNetwork = true;
          ProtectSystem = "strict";
          ProtectHome = true;
          # Turso's logically read-only connection must coordinate the WAL as
          # its owner. Only the existing coordination file is writable; database,
          # WAL, approvals, journals and producer locks stay read-only.
          ReadWritePaths = [ "-/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db-tshm" ];
          ProtectKernelTunables = true;
          ProtectKernelModules = true;
          ProtectControlGroups = true;
          RestrictSUIDSGID = true;
          RestrictNamespaces = true;
          RestrictAddressFamilies = [ "AF_UNIX" ];
          LockPersonality = true;
          MemoryDenyWriteExecute = true;
        };
      };

      # One process discovers, matures, builds, and stages the delayed lane.
      # There is no OnSuccess apply chain: a skipped check is not an update.
      nixos-update-delayed = onACPower (
        mkService "Quarantine, build, and stage remote NixOS input updates for next boot" "run-delayed"
      );

      nixos-update-delayed-catchup = onACPower (
        mkService "Retry an overdue delayed NixOS update check on AC power" "catch-up-delayed"
      );

      nixos-update-check-all = mkService "Check quarantined remote NixOS flake updates" "check-delayed manual";

      nixos-update-apply-delayed = mkService "Stage a checked NixOS update for next boot" "apply-delayed";

      # Metadata only: no builds/deployment, and no network work in status/Refresh.
      nixos-update-application-releases = {
        description = "Cache known upstream application release versions";
        wants = [ "network-online.target" ];
        after = [ "network-online.target" ];
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${updateWorker}/bin/update-worker check-applications";
          StateDirectory = "nixos-delayed-updates-v2";
          UMask = "0022";
          TimeoutStartSec = "6min";
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectHome = "read-only";
          RestrictAddressFamilies = [
            "AF_UNIX"
            "AF_INET"
            "AF_INET6"
          ];
        };
      };
    };

    timers = {
      nixos-package-availability = systemdLib.timer "Observe configured package sources hourly" {
        OnBootSec = "5min";
        OnUnitActiveSec = "1h";
        Persistent = false;
      };
      nixos-update-application-releases = systemdLib.timer "Refresh cached application release metadata" {
        OnBootSec = "10min";
        OnUnitActiveSec = "1h";
        RandomizedDelaySec = "5min";
        Persistent = false;
      };

      nixos-update-delayed = systemdLib.timer "Check quarantined NixOS flake inputs daily" {
        OnCalendar = "*-*-* 03:00:00";
        AccuracySec = "30m";
        RandomizedDelaySec = "30m";
        Unit = "nixos-update-delayed.service";
      };

      nixos-update-delayed-catchup =
        systemdLib.timer "Retry overdue delayed NixOS update checks when AC power is available"
          {
            OnCalendar = "*:0/30";
            AccuracySec = "1m";
            Persistent = false;
            RandomizedDelaySec = "5m";
            Unit = "nixos-update-delayed-catchup.service";
          };
    };
  };
}
