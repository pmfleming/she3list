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
    inherit (cfg) repositories workspaceRoots maxGiB;
  };
  writableRoots = lib.unique (cfg.workspaceRoots ++ cfg.repositories);
in
{
  options.services.build-cache-trim = {
    enable = lib.mkEnableOption "unprivileged Cargo cache trimming at system shutdown";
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
      description = "Soft budget per target directory; zero disables trimming.";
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
      description = "Trim local Cargo caches at system shutdown";
      wantedBy = [ "multi-user.target" ];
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
