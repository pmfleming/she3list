{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.storage-daemon;
  home = config.users.users.${cfg.user}.home;
  state = "${home}/.local/state/storage-daemon";
  shared = map (p: "${home}/${p}") [
    ".npm"
    ".gradle/caches"
    ".cache/rqlens/helpers"
    ".cache/pip"
    ".cache/bun"
    ".cache/.bun/install/cache"
    ".cache/ms-playwright"
    ".cargo/registry/cache"
    ".cargo/registry/src"
  ];
  # /tmp stays read-only for the units: agent sessions' temporary files
  # (/tmp/claude-<uid>) are measured there but removed only on the owner's
  # request, by the session daemon.
  writable = cfg.workspaceRoots ++ shared ++ [ state ];
  environment.STORAGE_DAEMON_CONFIG = "/etc/storage-daemon.json";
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
    RestrictSUIDSGID = true;
    LockPersonality = true;
  };
in
{
  options.services.storage-daemon = {
    enable = lib.mkEnableOption "Shelllist storage inventory and unattended cleanup";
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
    services.dbus.packages = [
      (pkgs.writeTextDir "share/dbus-1/services/org.laufan.StorageDaemon.service" ''
        [D-BUS Service]
        Name=org.laufan.StorageDaemon
        Exec=${cfg.package}/bin/storage-daemon
        SystemdService=storage-daemon.service
      '')
    ];
    systemd.user.services.storage-daemon = {
      description = "Shelllist storage inventory and cleanup";
      inherit environment;
      unitConfig.ConditionUser = cfg.user;
      serviceConfig = limits // {
        Type = "dbus";
        BusName = "org.laufan.StorageDaemon";
        ExecStart = "${cfg.package}/bin/storage-daemon";
        TimeoutStopSec = "15s";
      };
    };
    # Read-only inventory runs independently of the desktop. It takes the same
    # lock as manual work. Shutdown uses this bounded, persisted observation.
    systemd.services.storage-inventory = {
      description = "Measure storage without deleting files";
      inherit environment;
      after = [ "local-fs.target" ];
      unitConfig.RequiresMountsFor = [ home ] ++ cfg.workspaceRoots;
      serviceConfig = limits // {
        Type = "oneshot";
        User = cfg.user;
        ExecStart = "${cfg.package}/bin/storage-daemon inventory";
        # Up to 300 s for workspaces and caches, then up to 30 minutes for the
        # observation roots (the Nix store holds millions of entries).
        TimeoutStartSec = "40min";
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        ReadWritePaths = [ "-${state}" ];
      };
    };
    systemd.timers.storage-inventory = {
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnBootSec = "5min";
        OnUnitActiveSec = "12h";
        RandomizedDelaySec = "5min";
      };
    };
    # Cleanup while running: under free-space pressure, and housekeeping at
    # most every 12 hours. Almost every run only reads policy and free space
    # without the lock and exits; it yields to any operation holding the lock.
    # A pressure run is a scan, 600 s of removal and a scan; the start limit
    # covers that. Stopped (SIGTERM) before shutdown cleanup runs, so shutdown
    # never finds the lock held by it.
    systemd.services.storage-tend = {
      description = "Clean development caches while free space is low";
      inherit environment;
      after = [ "local-fs.target" ];
      conflicts = [ "shutdown.target" ];
      before = [ "shutdown.target" ];
      unitConfig.RequiresMountsFor = [ home ] ++ cfg.workspaceRoots;
      serviceConfig = limits // {
        Type = "oneshot";
        User = cfg.user;
        ExecStart = "${cfg.package}/bin/storage-daemon tend";
        TimeoutStartSec = "25min";
        TimeoutStopSec = "30s";
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        ReadWritePaths = map (p: "-" + p) writable;
      };
    };
    systemd.timers.storage-tend = {
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnBootSec = "10min";
        OnUnitInactiveSec = "5min";
      };
    };
    systemd.tmpfiles.rules = [
      "d ${state} 0700 ${cfg.user} ${config.users.users.${cfg.user}.group} - -"
    ];
    # The previous unit used stopIfChanged=false and remained armed across
    # switches. Keep its name with an inert definition so daemon-reload clears
    # the old ExecStop before it becomes unneeded or the machine shuts down.
    # Never stop/restart the old definition during the switch itself.
    systemd.services.build-cache-trim = {
      description = "Retired cleanup unit; storage-daemon owns development storage";
      restartIfChanged = false;
      stopIfChanged = false;
      unitConfig.StopWhenUnneeded = true;
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${pkgs.coreutils}/bin/true";
      };
    };
    systemd.services.storage-shutdown = {
      description = "Clean eligible development caches after user sessions stop";
      wantedBy = [ "multi-user.target" ];
      # Stopping reverses this order: these stop before shutdown cleanup runs.
      before = [
        "systemd-logind.service"
        "storage-inventory.service"
        "storage-tend.service"
      ];
      unitConfig.RequiresMountsFor = [ home ] ++ cfg.workspaceRoots;
      restartIfChanged = false;
      stopIfChanged = false;
      inherit environment;
      serviceConfig = limits // {
        Type = "oneshot";
        User = cfg.user;
        RemainAfterExit = true;
        ExecStart = "${pkgs.coreutils}/bin/true";
        ExecStop = "${cfg.package}/bin/storage-daemon shutdown";
        TimeoutStopSec = "60s";
        TimeoutStopFailureMode = "kill";
        KillMode = "control-group";
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        ReadWritePaths = map (p: "-" + p) writable;
      };
    };
  };
}
