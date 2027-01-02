{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.storage-daemon;
  home = config.users.users.${cfg.user}.home;
  limits = {
    NoNewPrivileges = true;
    UMask = "0077";
    Nice = 19;
    IOSchedulingClass = "idle";
    MemoryMax = "1G";
    # Cleanup holds every lock file of a cache open while removing it; a
    # Gradle cache has thousands. The default soft limit of 1024 failed
    # every Gradle cleanup with EMFILE.
    LimitNOFILE = "65536:524288";
    # Not RestrictSUIDSGID: its filter takes openat2 away, which is what keeps a removal
    # beneath its folder. Nothing that filters system calls is set here but this one, of
    # personality(2), which a removal does not need.
    LockPersonality = true;
  };
in
{
  options.services.storage-daemon = {
    enable = lib.mkEnableOption "Shelllist storage inventory and cleanup";
    package = lib.mkOption { type = lib.types.package; };
    user = lib.mkOption { type = lib.types.str; };
    workspaceRoots = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
    };
  };
  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.user != "root" && cfg.user != "0" && cfg.user != "";
        message = "Storage cleanup must run as a non-root user";
      }
    ];
    environment.systemPackages = [ cfg.package ];
    environment.etc."storage-daemon.json".text = builtins.toJSON {
      inherit home;
      workspace_roots = cfg.workspaceRoots;
      observation_roots = [
        "/nix/store"
        "/tmp"
        "/var/tmp"
        "/var/log/journal"
        "${home}/.cache"
        "/swapfile"
      ];
    };
    # Inventory and cleanup run here and nowhere else: with the session, and for
    # as long as it lasts. Nobody else opens the state.
    systemd.user.services.storage-daemon = {
      description = "Shelllist storage inventory and cleanup";
      wantedBy = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      after = [ "graphical-session.target" ];
      # A switch restarts the units of a user that have changed, and this one may be
      # in the middle of a cleanup. The new version begins with the next session.
      restartIfChanged = false;
      stopIfChanged = false;
      environment.STORAGE_DAEMON_CONFIG = "/etc/storage-daemon.json";
      unitConfig = {
        ConditionUser = cfg.user;
        # The unit never gives up, and waits longer each time: 2, 4, 8, 15, then
        # 30 seconds.
        StartLimitIntervalSec = 0;
      };
      serviceConfig = limits // {
        ExecStart = "${cfg.package}/bin/storage-daemon daemon";
        Restart = "on-failure";
        RestartSec = 2;
        RestartSteps = 4;
        RestartMaxDelaySec = 30;
        # The daemon says when it has run well for a minute, and the waits begin again at 2
        # seconds.
        NotifyAccess = "main";
        # When it is stopped it ends its work. If the session ends, and the owner
        # has switched that on, it then cleans for up to 45 seconds.
        TimeoutStopSec = "60s";
      };
    };
    # These two used stopIfChanged=false and remained armed across switches: their
    # ExecStop cleans when the machine shuts down. Keep the names with an inert
    # definition so daemon-reload clears the old ExecStop before they become
    # unneeded or the machine shuts down. Never stop/restart the old definition
    # during the switch itself.
    systemd.services = lib.genAttrs [ "build-cache-trim" "storage-shutdown" ] (_: {
      description = "Retired cleanup unit; storage-daemon owns development storage";
      restartIfChanged = false;
      stopIfChanged = false;
      unitConfig.StopWhenUnneeded = true;
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${pkgs.coreutils}/bin/true";
      };
    });
  };
}
