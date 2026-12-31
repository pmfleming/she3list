# The commands other programs call. Each sees only the pinned tools: PATH is
# replaced, not extended.
{
  lib,
  writeShellApplication,
  writeText,
  bash,
  bubblewrap,
  coreutils,
  diffutils,
  findutils,
  gawk,
  git,
  gnugrep,
  gnused,
  jq,
  patch,
  which,
  gcc,
  aeneas,
  charon,
  lean,
  aeneas-lean,
  workspace,
  kani,
  versions, # attrset recorded in every result
}:
let
  base = [
    bash
    coreutils
    diffutils
    findutils
    gawk
    git
    gnugrep
    gnused
    jq
    patch
    which
  ];
  toolchainJson = writeText "toolchain.json" (
    builtins.toJSON (
      versions
      // {
        # Changes whenever any tool, dependency, flag or gate script changes.
        store_paths = lib.mapAttrs (_: p: builtins.unsafeDiscardStringContext "${p}") {
          inherit
            lean
            aeneas
            charon
            aeneas-lean
            workspace
            kani
            ;
          gates = ../scripts;
        };
      }
    )
  );
  script =
    name: env: runtimeInputs:
    writeShellApplication {
      inherit name;
      runtimeInputs = base ++ runtimeInputs;
      inheritPath = false;
      # `finish` always exits, which shellcheck cannot see.
      excludeShellChecks = [ "SC2317" "SC2329" "SC2015" "SC2016" ];
      text = ''
        export LC_ALL=C.UTF-8
        export TOOLCHAIN_JSON=${toolchainJson}
        # Six threads per run unless the caller says otherwise.
        export LEAN_NUM_THREADS="''${LEAN_NUM_THREADS:-6}"
        export CARGO_BUILD_JOBS="''${CARGO_BUILD_JOBS:-6}"
        # Inherited settings that could change what the tools do.
        unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN_CC LAKE LAKE_HOME LAKE_CONFIG ELAN_TOOLCHAIN \
          RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CHARON_ARGS RUSTUP_TOOLCHAIN COMPARATOR_BWRAP LAKE_INADVISABLY_NO_SANDBOX
        ${lib.toShellVars env}
        # Neither Cargo nor Lake should read or write the user's caches.
        export LAKE_CACHE_DIR=""
      ''
      + builtins.readFile (../scripts + "/${name}.sh");
    };
  lean-check = script "lean-check" {
    CONTRACTS_AWK = "${../scripts/contracts.awk}";
    WORKSPACE = "${workspace}";
  } [
    aeneas
    charon
    lean
    bubblewrap
  ];
  kani-check = script "kani-check" { } [
    kani
    gcc
  ];
  probe = script "probe" { WORKSPACE = "${workspace}"; } [
    aeneas
    charon
    lean
  ];
in
{
  inherit toolchainJson probe;
  inherit kani-check lean-check;
  # The two checks bring their own tools.
  selftest = script "selftest" { } [
    lean-check
    kani-check
  ];
}
