{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.update-daemon;
  systemdLib = import ./systemd.nix;
  # What is pending can be another one after a check, also when a part of it failed: each part
  # keeps what it found by itself.
  thenBuild = {
    onSuccess = [ "nixos-update-build.service" ];
    onFailure = [ "nixos-update-build.service" ];
  };
  build = systemdLib.nixBuildService {
    ExecStart = "${cfg.package}/bin/update-worker build-pending";
    StateDirectory = "nixos-delayed-updates-v2";
    # Above the worker's own 6 h deadline and its 2 s TERM grace.
    TimeoutStartSec = "6h 5min";
    # Who turns it off stops it, and that is no failure.
    SuccessExitStatus = 143;
  };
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
      description = "Allow the person whose system it is to request validated check, update and reboot actions.";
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
        # Whether the person builds on battery is in the ledger, and without this file, which
        # exists already, nobody reads that. The reader of the observations has the same.
        ReadWritePaths = [ "-/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db-tshm" ];
        ProtectHome = true;
        PrivateTmp = true;
        RestrictAddressFamilies = [ "AF_UNIX" ];
      };
    };
    # Builds what is pending where the person has chosen that, and ends at once where not: the
    # settings are in the ledger of root, and `src/building.rs` says when there may be a build.
    # It is started by each check of the system, however that ended and whoever asked for it
    # (also by the hourly ones that find nothing to do), by mains power when it comes, and by
    # the setting when it is turned on.
    systemd.services.nixos-update-check = thenBuild;
    systemd.services.nixos-update-check-all = thenBuild;
    systemd.services.nixos-package-availability = thenBuild;
    services.udev.extraRules = ''
      ACTION=="add|change", SUBSYSTEM=="power_supply", ATTR{online}=="1", RUN+="${pkgs.systemd}/bin/systemctl start --no-block nixos-update-build.service"
    '';
    # Nothing is built on mains power before UPower says how the battery is, so it is there, and
    # when it has started that is another reason to look again. An attempt that fails is none:
    # every question to UPower is one. Where a configuration turns it off, the unit begins all
    # the same.
    services.upower.enable = lib.mkDefault true;
    systemd.services.upower = lib.mkIf config.services.upower.enable {
      # Without the sandbox of UPower, and never a reason for it to fail.
      serviceConfig.ExecStartPost = "-+${pkgs.systemd}/bin/systemctl start --no-block nixos-update-build.service";
    };
    systemd.services.nixos-update-build =
      build
      // {
        description = "Build the pending updates without installing them";
        wants = build.wants ++ [ "upower.service" ];
        after = build.after ++ [ "upower.service" ];
        # A charger can come and go many times in a row.
        unitConfig.StartLimitIntervalSec = 0;
      };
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
