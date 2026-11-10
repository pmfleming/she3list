{
  description = "Systemd-scheduled privileged update worker";
  inputs.daemonFramework.url = "git+file:../daemon-framework";
  outputs = { daemonFramework, ... }: {
    # The host supplies its already-pinned package set and shared deployment
    # helpers. This package adds no competing framework/nixpkgs revision.
    lib.mkPackage = args: import ./package.nix (args // {
      daemonSource = daemonFramework.lib.daemonSource args.pkgs;
    });
    lib.mkRebuild = import ./nix/rebuild-package.nix;
    # Independent unprivileged maintenance; never dispatched by the root worker.
    lib.mkBuildCachePackage = import ./nix/build-cache-package.nix;
    nixosModules.system = import ./nix/system-updates.nix;
    nixosModules.tools = import ./nix/tool-updates.nix;
    nixosModules.session = import ./nix/session-module.nix;
    nixosModules.buildCache = import ./nix/build-cache-module.nix;
    # Pure public wire contract; consumers do not build or import the privileged worker.
    lib.readinessSource =
      pkgs:
      pkgs.lib.fileset.toSource {
        root = ./crates/shelllist-update-status;
        fileset = ./crates/shelllist-update-status;
      };
  };
}
