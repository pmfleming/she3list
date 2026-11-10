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
  };
  config = lib.mkIf cfg.enable {
    environment.systemPackages = [
      cfg.package
      activation
    ];
    services.dbus.packages = [ activation ];
    systemd.user.services.update-daemon = {
      description = "Update history, observations and desktop delivery";
      wantedBy = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      after = [ "graphical-session-pre.target" ];
      path = [ pkgs.systemd ];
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
        NoNewPrivileges = true;
        UMask = "0077";
        TimeoutStopSec = 10;
      };
    };
  };
}
