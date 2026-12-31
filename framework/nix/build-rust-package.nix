# Build selected workspace packages, and only those, with crane.
#
# `cargoPackages` become `-p` flags on every Cargo call. Cargo merges features
# across all the packages one call selects, so never pass `--workspace` here:
# a daemon would then be compiled with features only another daemon asked for.
# Runtime and test hooks belong only to the real package; the dependency layer
# contains stub targets.
{
  pkgs,
  craneLib,
  workspace,
  lockFile,
}:
args@{
  cargoPackages,
  members ? [ ],
  files,
  ...
}:
let
  inherit (pkgs) lib;
  packageFlags = lib.concatMap (name: [
    "-p"
    name
  ]) cargoPackages;
  cargoExtraArgs = "--locked --offline";
  cargoBuildExtraArgs = lib.escapeShellArgs (packageFlags ++ (args.cargoBuildFlags or [ ]));
  testFlags = packageFlags ++ (args.cargoTestFlags or [ ]);
  # `testTargets` picks files from tests/, which the stubs of the dependency layer lack.
  cargoTestExtraArgs = lib.escapeShellArgs (
    testFlags ++ (args.testTargets or [ ]) ++ [ "--" ] ++ (args.checkFlags or [ ])
  );
  cargoVendorDir = craneLib.vendorCargoDeps { cargoLock = lockFile; };
  common =
    builtins.removeAttrs args [
      "cargoPackages"
      "members"
      "files"
      "cargoBuildFlags"
      "cargoTestFlags"
      "checkFlags"
      "testTargets"
      "passthru"
    ]
    // {
      inherit
        cargoExtraArgs
        cargoBuildExtraArgs
        cargoTestExtraArgs
        cargoVendorDir
        ;
      strictDeps = true;
    };
  # Keep nativeCheckInputs in both layers: differing PKG_CONFIG_PATH values
  # can otherwise force native dependencies to recompile in the real package.
  cargoArtifacts =
    args.cargoArtifacts or (craneLib.buildDepsOnly (
      builtins.removeAttrs common [
        "postInstall"
        "postFixup"
        "postCheck"
        "installPhase"
        "HYPRIDLE_TEST_BIN"
        "meta"
      ]
      // {
        dummySrc = workspace.dummy;
        # Crane's default first runs `cargo check` over every workspace member.
        buildPhaseCargoCommand = "cargoWithProfile build ${cargoExtraArgs} ${cargoBuildExtraArgs}";
        # Compile test dependencies, but never execute stub tests or real hooks.
        cargoTestExtraArgs = lib.escapeShellArgs (testFlags ++ [ "--no-run" ]);
      }
    ));
in
craneLib.buildPackage (
  common
  // {
    inherit cargoArtifacts;
    src = workspace.source { inherit members files; };
    passthru = (args.passthru or { }) // {
      # Explicitly retained by the deployment check cache, not the runtime closure.
      rebuildCache = [
        cargoArtifacts
        cargoVendorDir
      ];
    };
  }
)
