# Framework packages plus the builders every daemon uses.
{
  nixpkgs,
  crane,
  toolchainFor,
  system,
  pkgs,
  root,
}:
let
  toolchain = toolchainFor pkgs;
  buildersFor =
    pkgs:
    let
      toolchain = toolchainFor pkgs;
      craneLib = (crane.mkLib pkgs).overrideToolchain (_: toolchain.rust);
      workspace = import ./nix/workspace-source.nix { inherit pkgs craneLib root; };
    in
    {
      inherit workspace craneLib;
      inherit (toolchain) rustPlatform;
      buildRustPackage = import ./nix/build-rust-package.nix {
        inherit pkgs craneLib workspace;
        lockFile = root + "/Cargo.lock";
      };
    };
  inherit (buildersFor pkgs) buildRustPackage;

  protocolBindings = buildRustPackage {
    pname = "shelllist-protocol-js";
    version = "0.1.0";
    cargoPackages = [ "shelllist-daemon-core" ];
    files = ./crates/shelllist-daemon-core;
    cargoBuildFlags = [
      "--bin"
      "shelllist-protocol-js"
    ];
    cargoTestFlags = [
      "--bin"
      "shelllist-protocol-js"
    ];
    meta = {
      description = "Generate Shelllist JavaScript bindings from daemon protocol registries";
      license = pkgs.lib.licenses.mit;
      mainProgram = "shelllist-protocol-js";
      platforms = [ system ];
    };
  };

  localBuild = buildRustPackage {
    pname = "local-build";
    version = "0.1.0";
    cargoPackages = [ "shelllist-local-build" ];
    members = [ "framework/crates/shelllist-local-build" ];
    files = ./crates/shelllist-local-build;
    nativeBuildInputs = [ pkgs.makeWrapper ];
    nativeCheckInputs = [ pkgs.git ];
    postInstall = ''
      wrapProgram $out/bin/local-build \
        --prefix PATH : ${
          pkgs.lib.makeBinPath [
            pkgs.git
            pkgs.nix
          ]
        }
    '';
    # Fixtures intercept Nix through PATH, without the runtime wrapper.
    passthru.unwrappedProgram = "${localBuild}/bin/.local-build-wrapped";
    meta = {
      description = "Build one snapshot of the current local Shelllist development graph";
      license = pkgs.lib.licenses.mit;
      mainProgram = "local-build";
      platforms = [ system ];
    };
  };

  # The acceptance script runs Cargo in the tree it is given.
  acceptanceSource = (buildersFor pkgs).workspace.source {
    members = [ ];
    files = ./crates;
  };
in
{
  inherit toolchain buildersFor;

  packages = {
    inherit protocolBindings localBuild;
    hyprlandAcceptance = pkgs.writeShellApplication {
      name = "hyprland-ipc-acceptance";
      runtimeInputs = toolchain.packages ++ [ pkgs.coreutils ];
      text = ''
        export WORKSPACE_TEST_WESTON="''${WORKSPACE_TEST_WESTON:-${pkgs.weston}}"
        if (( $# == 0 )); then
          set -- ${acceptanceSource}
        fi
        exec ${pkgs.bash}/bin/bash ${./tests/run-hyprland-acceptance.sh} "$@"
      '';
    };
  };

  checks = {
    toolchain = toolchain.check;
    framework = buildRustPackage {
      pname = "daemon-framework-workspace-check";
      version = "0.1.0";
      cargoPackages = [
        "shelllist-daemon-core"
        "shelllist-daemon-tokio"
        "shelllist-hyprland"
        "shelllist-search"
        "shelllist-local-build"
      ];
      members = [ "framework/crates/shelllist-local-build" ];
      files = ./crates;
      nativeCheckInputs = [
        pkgs.dbus
        pkgs.git
      ];
      installPhase = "touch $out";
    };
  };
}
