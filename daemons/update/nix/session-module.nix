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
      description = ''
        Let wheel members (the update session runs as a user service, outside
        any logind session) start the fixed check, retry, update and reboot
        units behind `updates.runAction`. Only the `start` verb on these names
        is allowed; an update instance is a plan identity the worker verifies.
      '';
    };
  };
  config = lib.mkIf cfg.enable {
    # Kept equal to crates/shelllist-update-session/src/actions.rs by a test.
    security.polkit.extraConfig = lib.mkIf cfg.actions ''
      // update-daemon: start (never stop/restart/enable) fixed update units.
      polkit.addRule(function(action, subject) {
        if (action.id !== "org.freedesktop.systemd1.manage-units"
            || action.lookup("verb") !== "start"
            || !subject.isInGroup("wheel")) {
          return polkit.Result.NOT_HANDLED;
        }
        var unit = action.lookup("unit");
        var units = [
          "nixos-update-check-all.service",
          "nixos-ai-tools-check.service",
          "nixos-update-application-releases.service",
          "nixos-package-availability.service",
          "nixos-update-reboot.service"
        ];
        // Update a plan the worker published: its 16-hex identity names the instance.
        if (/^nixos-update-apply@[0-9a-f]{16}\.service$/.test(unit)) {
          return polkit.Result.YES;
        }
        var tools = ["claude", "codex", "antigravity", "pi", "t3"];
        for (var i = 0; i < tools.length; i++) {
          units.push("nixos-ai-tools-retry@" + tools[i] + ".service");
        }
        return units.indexOf(unit) >= 0 ? polkit.Result.YES : polkit.Result.NOT_HANDLED;
      });
    '';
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
