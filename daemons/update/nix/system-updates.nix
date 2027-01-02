{ updateWorker, ... }:

let
  systemdLib = import ./systemd.nix;
  # After a stop or the worker's own deadline an activation may run for up to
  # ACTIVATION_GRACE (10 min), and each recovery step gets a 2 min deadline plus
  # that grace when it activates. The longest path, a rollback journal restored
  # with a switch and a boot activation, needs about 26 min. Unit limits sit
  # above the worker's so that systemd never kills a switch first.
  deploymentStop = "30min";
  # Units that deploy must survive the switch they perform.
  deploymentUnit = {
    restartIfChanged = false;
    stopIfChanged = false;
    unitConfig.X-StopOnRemoval = false;
  };
  mkService =
    description: command:
    systemdLib.nixBuildService {
      ExecStart = "${updateWorker}/bin/update-worker ${command}";
      StateDirectory = "nixos-delayed-updates-v2";
      # Above the worker's own 6 h deadline and its 2 s TERM grace.
      TimeoutStartSec = "6h 5min";
    }
    // {
      inherit description;
    };
  checkService =
    description: arguments:
    systemdLib.nixBuildService {
      ExecStart = "${updateWorker}/bin/update-worker check-all${arguments}";
      StateDirectory = [
        "nixos-delayed-updates-v2"
        "nixos-ai-tools"
      ];
      TimeoutStartSec = "31min";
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
          # A call that is under way has 2.5 seconds and is answered.
          TimeoutStopSec = "3s";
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
          # Every unprivileged observation read activates one instance; its
          # routine start/stop lines would flood the journal. Reader errors
          # (stderr, logged at warning) and failed activations still pass.
          SyslogLevel = "warning";
          LogLevelMax = "notice";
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
      # is after the next boot or a day later. The worker reserves the attempt
      # before reading any sources.
      nixos-update-check = checkService "Check for NixOS, package and AI-tool updates (no builds)" " daily";

      # "Check now" from the panel: the same check without the daily condition.
      nixos-update-check-all = checkService "Check now for NixOS, package and AI-tool updates (no builds)" "";

      # The owner's Update (session action "update"). %i is the identity of a
      # plan the worker published; the worker recomputes the pending set and
      # refuses anything else. It builds the approved configuration against
      # the lock the last rebuild deployed and switches now. Owner-requested,
      # so it builds like a rebuild, not at background priority.
      "nixos-update-apply@" = deploymentUnit // {
        description = "Update pending plan %i: build and switch now";
        wants = [ "network-online.target" ];
        after = [ "network-online.target" ];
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
          # The worker's 6 h deadline plus an activation and its rollback.
          TimeoutStartSec = "6h 35min";
          TimeoutStopSec = deploymentStop;
          # TERM reaches only the worker; it lets an activation finish.
          KillMode = "mixed";
        };
      };

      # Recover an interrupted update or generation rollback (session action
      # "recover"). Fixed command, no arguments: the worker takes the deployment
      # lock and restores or commits exactly what its journal records.
      nixos-update-recover = deploymentUnit // {
        description = "Recover an interrupted NixOS deployment";
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${updateWorker}/bin/update-worker recover";
          StateDirectory = [
            "nixos-delayed-updates-v2"
            "nixos-ai-tools"
          ];
          StateDirectoryMode = "0755";
          UMask = "0022";
          # The worker's 1 h deadline plus an activation and its rollback.
          TimeoutStartSec = "1h 35min";
          TimeoutStopSec = deploymentStop;
          KillMode = "mixed";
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
    # The worker uses elapsed boot time to admit one attempt per day.
    timers.nixos-update-check = systemdLib.timer "Check for updates after boot, then daily" {
      OnBootSec = "3min";
      OnCalendar = "hourly";
      AccuracySec = "1min";
      Persistent = false;
      Unit = "nixos-update-check.service";
    };
  };
}
