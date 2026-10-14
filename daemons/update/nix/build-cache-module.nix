{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.build-cache-trim;
  package = import ./build-cache-package.nix {
    inherit pkgs;
    inherit (cfg)
      repositories
      workspaceRoots
      maxGiB
      retentionDays
      ;
    cacheHome = if cfg.sharedCaches.enable then home else null;
    sharedMaxGiB = cfg.sharedCaches.maxGiB;
  };
  home = config.users.users.${cfg.user}.home;
  sharedPaths = lib.optionals cfg.sharedCaches.enable (
    map (path: "${home}/${path}") [
      ".npm/_cacache"
      ".npm/_npx"
      ".gradle/caches"
      ".cache/rqlens/helpers"
      ".cache/.bun/install/cache"
      ".cache/bun"
      ".cache/node-gyp"
      ".cache/qmltestrunner/qmlcache"
      ".cache/pip"
      ".cache/Google"
    ]
  );
  writableRoots = lib.unique (cfg.workspaceRoots ++ cfg.repositories ++ sharedPaths);
in
{
  options.services.build-cache-trim = {
    enable = lib.mkEnableOption "unprivileged build-cache trimming at system shutdown";
    user = lib.mkOption {
      type = lib.types.str;
      description = "Non-root account that owns the configured repositories.";
    };
    repositories = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Optional explicit repository roots outside the discovery workspaces.";
    };
    workspaceRoots = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Absolute workspace directories scanned for Git checkouts on every shutdown; new repositories are included automatically.";
    };
    maxGiB = lib.mkOption {
      type = lib.types.ints.unsigned;
      default = 4;
      description = "Soft Cargo budget per target directory; zero disables all trimming.";
    };
    retentionDays = lib.mkOption {
      type = lib.types.ints.positive;
      default = 14;
      description = "Minimum age of every entry before pruning non-Cargo outputs or shared caches.";
    };
    sharedCaches = {
      enable = lib.mkEnableOption "age-gated cleanup of recognized shared development caches";
      maxGiB = lib.mkOption {
        type = lib.types.ints.positive;
        default = 1;
        description = "Soft budget per shared cache group; recent or active caches may exceed it.";
      };
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = writableRoots != [ ] && builtins.all (lib.hasPrefix "/") writableRoots;
        message = "build-cache-trim requires absolute workspace or repository paths";
      }
      {
        assertion = cfg.user != "" && cfg.user != "root" && cfg.user != "0";
        message = "build-cache-trim requires a non-root user";
      }
    ];
    environment.systemPackages = [ package ];
    systemd.services.build-cache-trim = {
      description = "Trim local build and development caches at system shutdown";
      wantedBy = [ "multi-user.target" ];
      # user@ instances/session scopes start after logind, so reverse shutdown
      # ordering stops them first. Do not order before user.slice: that slice
      # precedes basic.target and would create a boot ordering cycle.
      before = [ "systemd-logind.service" ];
      # Arm at boot without a resident process. ExecStop runs before the mounts
      # needed by the repositories are torn down (reverse of RequiresMountsFor).
      # A shutdown-target ExecStart would race their unmount jobs instead.
      unitConfig.RequiresMountsFor = writableRoots;
      # Ordinary NixOS switches must not trigger cleanup by restarting/stopping
      # this armed unit. Explicit manual stops still run its stop action.
      restartIfChanged = false;
      stopIfChanged = false;
      serviceConfig = {
        Type = "oneshot";
        User = cfg.user;
        RemainAfterExit = true;
        ExecStart = "${pkgs.coreutils}/bin/true";
        ExecStop = lib.getExe package;
        TimeoutStartSec = "10s";
        TimeoutStopSec = "60s";
        TimeoutStopFailureMode = "kill";
        KillMode = "control-group";
        Nice = 19;
        IOSchedulingClass = "idle";
        CPUQuota = "100%";
        MemoryMax = "512M";
        NoNewPrivileges = true;
        UMask = "0077";
        RestrictSUIDSGID = true;
        LockPersonality = true;
        RestrictAddressFamilies = [ "AF_UNIX" ];
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        ReadWritePaths = map (path: "-" + path) writableRoots;
        PrivateTmp = true;
      };
    };
  };
}
