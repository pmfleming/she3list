{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.update-daemon;
  systemdLib = import ./systemd.nix;
in
{
  options.services.update-daemon = {
    enable = lib.mkEnableOption "the unprivileged update session API";
    shelllistCommand = lib.mkOption {
      type = lib.types.str;
      default = "/etc/profiles/per-user/%u/bin/shelllist";
      description = "Session frontend launcher; systemd expands the user specifier.";
    };
    package = lib.mkOption {
      type = lib.types.package;
      description = "Matched update worker/session package.";
    };
    actions = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Allow wheel members to request validated check, update and reboot actions.";
    };
    buildInBackground = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Build what a check found before anybody asks for the update. It is installed only on Update.";
    };
  };
  config = lib.mkIf cfg.enable {
    # Authorize access to the broker socket, not generic systemd unit management.
    systemd.sockets.nixos-update-actions = lib.mkIf cfg.actions {
      wantedBy = [ "sockets.target" ];
      socketConfig = {
        ListenStream = "/run/nixos-update-actions.sock";
        SocketMode = "0660";
        SocketGroup = "wheel";
        Accept = true;
        MaxConnections = 4;
        Backlog = 4;
        RemoveOnStop = true;
      };
    };
    systemd.services."nixos-update-actions@" = lib.mkIf cfg.actions {
      description = "Validate one local update action";
      serviceConfig = {
        Type = "exec";
        ExecStart = "${cfg.package}/bin/update-worker action-service";
        StandardInput = "socket";
        StandardOutput = "inherit";
        StandardError = "journal";
        RuntimeMaxSec = "4s";
        # A stop lets the worker TERM its systemctl child (2 s grace) and reply.
        TimeoutStopSec = "3s";
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        RestrictAddressFamilies = [ "AF_UNIX" ];
      };
    };
    # Each check starts it, also the hourly ones that find nothing to do, and each plan is
    # built once. Without the option there is no such unit, and only Update builds.
    systemd.services.nixos-update-check = lib.mkIf cfg.buildInBackground {
      onSuccess = [ "nixos-update-build.service" ];
    };
    systemd.services.nixos-update-build = lib.mkIf cfg.buildInBackground (
      systemdLib.nixBuildService {
        ExecStart = "${cfg.package}/bin/update-worker build-pending";
        StateDirectory = "nixos-delayed-updates-v2";
        # Above the worker's own 6 h deadline and its 2 s TERM grace.
        TimeoutStartSec = "6h 5min";
      }
      // {
        description = "Build the pending updates without installing them";
        # The one place that says when the computer builds by itself: on mains power. On
        # battery it is skipped, and the next check starts it again.
        unitConfig.ConditionACPower = true;
      }
    );
    environment.systemPackages = [ cfg.package ];
    systemd.user.services.update-daemon = {
      description = "Update history, observations and desktop delivery";
      wantedBy = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      after = [ "graphical-session-pre.target" ];
      path = [ pkgs.systemd ];
      # The unit never gives up, and waits longer each time: 2, 4, 8, 15, then 30 seconds.
      unitConfig.StartLimitIntervalSec = 0;
      environment = {
        BAR_DAEMON_UPDATE_WORKER = "${cfg.package}/bin/update-worker";
        BAR_DAEMON_SHELLLIST = cfg.shelllistCommand;
      };
      serviceConfig = {
        ExecStart = "${cfg.package}/bin/update-daemon daemon";
        Restart = "on-failure";
        RestartSec = 2;
        RestartSteps = 4;
        RestartMaxDelaySec = 30;
        NoNewPrivileges = true;
        UMask = "0077";
        TimeoutStopSec = 10;
      };
    };
  };
}
