{
  pkgs,
  repositories ? [ ],
  workspaceRoots ? [ ],
  maxGiB ? 4,
}:
let
  inherit (pkgs) lib;
  source = lib.fileset.toSource {
    root = ../scripts;
    fileset = lib.fileset.unions [
      ../scripts/build-cache-service.py
      ../scripts/trim-build-cache.py
    ];
  };
  configuration = pkgs.writeText "build-cache-trim.json" (
    builtins.toJSON {
      inherit repositories;
      workspace_roots = workspaceRoots;
      max_gib = maxGiB;
    }
  );
  testSource = lib.fileset.toSource {
    root = ../scripts;
    fileset = lib.fileset.unions [
      ../scripts/build-cache-service.py
      ../scripts/trim-build-cache.py
      ../scripts/test_trim_build_cache.py
      ../scripts/test_build_cache_service.py
    ];
  };
  tests =
    pkgs.runCommand "build-cache-trim-tests"
      {
        nativeBuildInputs = with pkgs; [
          python3
          git
          coreutils
        ];
      }
      ''
        export HOME="$TMPDIR/home"
        mkdir -p "$HOME"
        python3 -I ${testSource}/test_trim_build_cache.py -v
        python3 -I ${testSource}/test_build_cache_service.py -v
        touch "$out"
      '';
in
assert lib.assertMsg (
  builtins.isInt maxGiB && maxGiB >= 0
) "cache budget must be a non-negative integer";
assert lib.assertMsg (
  builtins.isList repositories
  && builtins.all (path: builtins.isString path && lib.hasPrefix "/" path) repositories
) "cache repositories must be absolute path strings";
assert lib.assertMsg (
  builtins.isList workspaceRoots
  && builtins.all (path: builtins.isString path && lib.hasPrefix "/" path) workspaceRoots
) "cache workspace roots must be absolute path strings";
pkgs.writeShellApplication {
  name = "build-cache-trim";
  runtimeInputs = with pkgs; [
    python3
    git
    coreutils
  ];
  text = ''
    exec python3 -I ${source}/build-cache-service.py ${configuration} "$@"
  '';
  derivationArgs.passthru = { inherit tests; };
  meta = {
    description = "Unprivileged, bounded Cargo cache maintenance";
    platforms = lib.platforms.linux;
    mainProgram = "build-cache-trim";
  };
}
