{
  description = "Systemd-scheduled privileged update worker";
  # Explicit even though empty: local-build inspects every project's input graph.
  inputs = { };
  outputs = _: {
    # The host supplies its already-pinned package set and shared deployment
    # helpers. This package adds no competing framework/nixpkgs revision.
    lib.mkPackage = import ./package.nix;
    # Independent unprivileged maintenance; never dispatched by the root worker.
    lib.mkBuildCachePackage = import ./nix/build-cache-package.nix;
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
