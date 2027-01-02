{
  self,
  pkgs,
  buildersFor,
  nixpkgs,
  system,
  localBuild,
  root,
  ...
}:
{
  lib = {
    # The host supplies its already-pinned package set and shared deployment
    # helpers; its settings are compiled into the worker.
    mkPackage =
      args:
      import ./package.nix (
        args
        // {
          inherit (buildersFor args.pkgs) workspace rustPlatform;
          lockFile = root + "/Cargo.lock";
        }
      );
    mkScript = import ./nix/script-package.nix;
    deploymentLock = import ./nix/deployment-lock.nix;
    mkRebuild = import ./nix/rebuild-package.nix;
    packageSelections = import ./nix/package-selections.nix;
  };

  # Builds and tests the worker with placeholder host settings. A host must call
  # lib.update.mkPackage with its own.
  packages.default = self.lib.mkPackage {
    inherit pkgs;
    hostName = "example-host";
    username = "example-user";
    manualInputs = [ ];
    localBuildHelper = pkgs.lib.getExe localBuild;
    localBuildTestHelper = localBuild.unwrappedProgram;
    piExtensions = pkgs.emptyDirectory;
    fallbacks = { };
  };

  checks.modules = import ./nix/tests/modules.nix { inherit self pkgs nixpkgs system; };

  # It boots a virtual machine.
  checks.units = import ./nix/tests/units.nix { inherit self pkgs; };

  nixosModules = {
    generationRetention = import ./nix/generation-retention.nix;
    # Independent unprivileged maintenance; never dispatched by the root worker.
    inventory = import ./nix/application-inventory.nix;
    system = import ./nix/system-updates.nix;
    tools = import ./nix/tool-updates.nix;
    session = import ./nix/session-module.nix;
  };
}
