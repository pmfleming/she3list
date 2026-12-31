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
  tv,
  rust,
  versions, # attrset recorded in every result
  flakeLock,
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
  # What a check records as its toolchain: only its own tools, so that a new Kani
  # does not make Lean proofs stale, and always the lock file of this flake.
  toolchainJson =
    names: tools:
    writeText "toolchain.json" (
      builtins.toJSON {
        flake_lock_sha256 = builtins.hashFile "sha256" flakeLock;
        versions = lib.getAttrs names versions;
        store_paths = lib.mapAttrs (_: p: builtins.unsafeDiscardStringContext "${p}") tools;
      }
    );
  script =
    name: env: runtimeInputs:
    writeShellApplication {
      inherit name;
      runtimeInputs = base ++ runtimeInputs;
      inheritPath = false;
      # `finish` always exits, which shellcheck cannot see.
      excludeShellChecks = [ "SC2317" "SC2329" "SC2015" "SC2016" "SC2034" ];
      text = ''
        export LC_ALL=C.UTF-8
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
      + lib.optionalString (env ? TOOLCHAIN_JSON) (builtins.readFile ../scripts/common.sh)
      + builtins.readFile (../scripts + "/${name}.sh");
    };
  # Procedural macros, the contract attribute among them, need a linker.
  lean-check = script "lean-check" {
    TOOLCHAIN_JSON = "${toolchainJson [ "lean" "aeneas" "charon" "mathlib" ] {
      inherit lean aeneas charon aeneas-lean workspace;
    }}";
    MODELS_AWK = "${../scripts/models.awk}";
    RESTS_ON_LEAN = "${../scripts/RestsOn.lean}";
    WORKSPACE = "${workspace}";
  } [
    aeneas
    charon
    lean
    bubblewrap
    gcc
  ];
  kani-check = script "kani-check" {
    TOOLCHAIN_JSON = "${toolchainJson [ "kani" ] { inherit kani; }}";
  } [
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
  inherit lean-check kani-check probe;
  # The two checks bring their own tools; `tv` asks Cargo about the samples.
  selftest = script "selftest" { } [
    lean-check
    kani-check
    tv
    rust
  ];
}
