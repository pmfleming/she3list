# The Aeneas support library for Lean, with Mathlib and its other dependencies,
# compiled and ready to be used as a set of read-only Lake packages.
#
#   $out/packages/<name>/        one Lake package each, with its .olean files
#   $out/package-overrides.json  copy to a project's .lake/ to use them
{
  lib,
  stdenvNoCC,
  fetchzip,
  cacert,
  curl,
  git,
  lean,
  aeneasSrc, # the Aeneas source tree
  packageHashes, # name -> hash, for each package in Aeneas's lake-manifest.json
  mathlibCacheHash,
}:
let
  leanDir = "${aeneasSrc}/backends/lean";
  manifest = lib.importJSON "${leanDir}/lake-manifest.json";

  sources = lib.listToAttrs (
    map (
      p:
      lib.nameValuePair p.name (fetchzip {
        name = "${p.name}-source";
        url = "${lib.removeSuffix ".git" p.url}/archive/${p.rev}.tar.gz";
        hash = packageHashes.${p.name};
      })
    ) manifest.packages
  );

  overrides =
    dir:
    builtins.toJSON {
      version = "1.2.0";
      packages = map (p: {
        type = "path";
        scope = "";
        inherit (p) name configFile;
        manifestFile = "lake-manifest.json";
        inherited = p.name != "aeneas";
        dir = "${dir}/${p.name}";
      }) (manifest.packages ++ [
        {
          name = "aeneas";
          configFile = "lakefile.lean";
        }
      ]);
    };

  # Lays the packages out under ./packages and points Lake at them. Aeneas's
  # lakefile decides at load time, from $CI, whether to precompile a library;
  # fix the answer so that a consumer and this build always agree.
  setup = ''
    export HOME=$TMPDIR
    mkdir packages
    ${lib.concatMapStrings (p: ''
      cp -r ${sources.${p.name}} packages/${p.name}
    '') manifest.packages}
    cp -r ${leanDir} packages/aeneas
    chmod -R u+w packages
    substituteInPlace packages/aeneas/lakefile.lean \
      --replace-fail "precompileModules := notCI" "precompileModules := false"
    mkdir -p packages/aeneas/.lake
    cp ${builtins.toFile "overrides.json" (overrides "..")} packages/aeneas/.lake/package-overrides.json
    cd packages/aeneas
    # Every Mathlib module Aeneas imports; the cache tool adds what they import.
    mathlibModules="$(grep -rhoE '^(public )?(meta )?import (all )?Mathlib[A-Za-z0-9_.]*' \
      --include='*.lean' . | grep -oE 'Mathlib.*' | sort -u)"
  '';

  # Compiled Mathlib modules from the Mathlib project's own cache. Compiling
  # them here would take hours. A fixed-output derivation: the hash pins them.
  mathlibCache = stdenvNoCC.mkDerivation {
    name = "mathlib-cache";
    nativeBuildInputs = [
      lean
      curl
      git
      cacert
    ];
    dontUnpack = true;
    buildPhase = ''
      ${setup}
      export MATHLIB_CACHE_DIR=$TMPDIR/ltar
      export SSL_CERT_FILE=${cacert}/etc/ssl/certs/ca-bundle.crt
      lake exe cache --repo=leanprover-community/mathlib4 get- $mathlibModules | tail -c 300
    '';
    installPhase = ''
      mkdir $out
      cp $MATHLIB_CACHE_DIR/*.ltar $out/
    '';
    dontFixup = true;
    outputHashMode = "recursive";
    outputHashAlgo = "sha256";
    outputHash = mathlibCacheHash;
  };
in
stdenvNoCC.mkDerivation {
  pname = "aeneas-lean";
  version = aeneasSrc.shortRev or "pinned";
  nativeBuildInputs = [
    lean
    curl
    git
  ];
  dontUnpack = true;
  buildPhase = ''
    runHook preBuild
    ${setup}
    export LEAN_NUM_THREADS=$NIX_BUILD_CORES
    mkdir $TMPDIR/ltar && cp ${mathlibCache}/*.ltar $TMPDIR/ltar/
    chmod -R u+w $TMPDIR/ltar
    export MATHLIB_CACHE_DIR=$TMPDIR/ltar
    # With every file present this only unpacks; the sandbox has no network.
    lake exe cache --repo=leanprover-community/mathlib4 get $mathlibModules | tail -c 300
    lake build Aeneas AeneasMeta
    cd ../..
    runHook postBuild
  '';
  installPhase = ''
    mkdir -p $out
    # Lake treats a module as stale, and tries to rebuild it in the read-only
    # store, if any of its outputs is missing: keep even the C files.
    rm -rf packages/*/.lake/build/bin
    cp -r packages $out/packages
    rm $out/packages/aeneas/.lake/package-overrides.json
    substitute ${builtins.toFile "overrides.json" (overrides "@out@/packages")} \
      $out/package-overrides.json --subst-var out
  '';
  dontFixup = true;
  passthru = { inherit mathlibCache sources; };
}
