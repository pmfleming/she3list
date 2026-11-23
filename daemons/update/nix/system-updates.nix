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
  # Observation steps are best effort ("-"): a failed source is recorded in
  # its own ledger and the final step still records the check and publishes
  # the pending set, naming what could not be read.
  checkService =
    description:
    systemdLib.nixBuildService {
      ExecStart = [
        "-${updateWorker}/bin/update-worker check-packages"
        "-${updateWorker}/bin/update-worker check-applications"
        "-${updateWorker}/bin/ai-tools check"
        "${updateWorker}/bin/update-worker check"
      ];
      StateDirectory = [
        "nixos-delayed-updates-v2"
        "nixos-ai-tools"
      ];
      TimeoutStartSec = "30min";
    }
    // {
      inherit description;
    };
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
      # Also started on request ("check-packages"); the daily check runs the same step.
      nixos-package-availability = mkService "Observe package versions and base inputs independently of rebuild approval" "check-packages";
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

      # The background check only observes: package versions, base inputs,
      # application releases and AI-tool releases, then the pending set. It
      # never builds, stages or activates. Nothing is retried; the next check
      # is after the next boot or a day later. `check-due` skips (exit 1) when
      # this boot already checked within the last day, including a rebuild.
      nixos-update-check =
        let
          service = checkService "Check for NixOS, package and AI-tool updates (no builds)";
        in
        service
        // {
          serviceConfig = service.serviceConfig // {
            ExecCondition = "${updateWorker}/bin/update-worker check-due";
          };
        };

      # "Check now" from the panel: the same check without the daily condition.
      nixos-update-check-all = checkService "Check now for NixOS, package and AI-tool updates (no builds)";

      nixos-update-apply-delayed = mkService "Stage a checked NixOS update for next boot" "apply-delayed";

      # The owner's Update (session action "update"). %i is the identity of a
      # plan the worker published; the worker recomputes the pending set and
      # refuses anything else. It builds the approved configuration against
      # the lock the last rebuild deployed and switches now. Owner-requested,
      # so it builds like a rebuild, not at background priority.
      "nixos-update-apply@" = {
        description = "Update pending plan %i: build and switch now";
        wants = [ "network-online.target" ];
        after = [ "network-online.target" ];
        # The switch this unit performs must not stop or restart it.
        restartIfChanged = false;
        stopIfChanged = false;
        unitConfig.X-StopOnRemoval = false;
        environment.NIX_CONFIG = ''
          max-jobs = 2
          cores = 8
        '';
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${updateWorker}/bin/update-worker update %i";
          StateDirectory = [
            "nixos-delayed-updates-v2"
            "nixos-ai-tools"
          ];
          StateDirectoryMode = "0755";
          UMask = "0022";
          TimeoutStartSec = "6h";
          TimeoutStopSec = "3min";
          KillMode = "mixed";
        };
      };

      # Session action "reboot"; refused while an update or rebuild runs.
      nixos-update-reboot = {
        description = "Reboot into the updated system";
        restartIfChanged = false;
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${updateWorker}/bin/update-worker reboot";
          StateDirectory = "nixos-delayed-updates-v2";
          UMask = "0022";
        };
      };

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

    # The only update timer. It wakes shortly after boot and hourly by the wall
    # clock (so suspend never postpones a due check by more than an hour);
    # `check-due` lets one check per boot, then one per day, run.
    timers.nixos-update-check = systemdLib.timer "Check for updates after boot, then daily" {
      OnBootSec = "3min";
      OnCalendar = "hourly";
      RandomizedDelaySec = "5min";
      AccuracySec = "1min";
      Persistent = false;
      Unit = "nixos-update-check.service";
    };
  };
}
