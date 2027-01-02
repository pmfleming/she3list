{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.update-daemon;
  activation = pkgs.writeTextDir "share/dbus-1/services/org.laufan.UpdateDaemon.service" ''
    [D-BUS Service]
    Name=org.laufan.UpdateDaemon
    Exec=${cfg.package}/bin/update-daemon
    SystemdService=update-daemon.service
  '';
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
    environment.systemPackages = [
      cfg.package
      activation
    ];
    services.dbus.packages = [ activation ];
    systemd.user.services.update-daemon = {
      description = "Update history, observations and desktop delivery";
      wantedBy = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      # Whoever shows the notices of this daemon is there first, and goes away after it.
      after = [
        "graphical-session-pre.target"
        "notification-daemon.service"
      ];
      path = [ pkgs.systemd ];
      # The unit never gives up, and waits longer each time: 2, 4, 8, 15, then 30 seconds.
      unitConfig.StartLimitIntervalSec = 0;
      environment = {
        BAR_DAEMON_UPDATE_WORKER = "${cfg.package}/bin/update-worker";
        BAR_DAEMON_SHELLLIST = cfg.shelllistCommand;
      };
      serviceConfig = {
        Type = "dbus";
        BusName = "org.laufan.UpdateDaemon";
        ExecStart = "${cfg.package}/bin/update-daemon";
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
