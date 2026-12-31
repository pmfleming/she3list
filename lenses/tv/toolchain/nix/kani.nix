# Kani: the upstream release bundle, patched for the Nix store, driven by the
# `kani`/`cargo-kani` front end built from the `kani-verifier` crate of the same version.
{
  lib,
  stdenv,
  fetchurl,
  fetchCrate,
  rustPlatform,
  makeWrapper,
  patchelf,
  gcc,
  kaniToolchain, # the exact Rust toolchain the bundle was built with
  version,
  bundleHash,
  srcHash,
  cargoHash,
}:
let
  home = stdenv.mkDerivation {
    pname = "kani-home";
    inherit version;
    src = fetchurl {
      url = "https://github.com/model-checking/kani/releases/download/kani-${version}/kani-${version}-x86_64-unknown-linux-gnu.tar.gz";
      hash = bundleHash;
    };
    nativeBuildInputs = [ patchelf ];
    dontConfigure = true;
    dontBuild = true;
    dontStrip = true;
    dontPatchELF = true;
    installPhase = ''
      runHook preInstall
      d=$out/kani-${version}
      mkdir -p $d
      cp -a . $d/
      interp="$(cat ${stdenv.cc}/nix-support/dynamic-linker)"
      for f in cbmc goto-analyzer goto-cc goto-instrument kissat kani-cov kani-driver; do
        patchelf --set-interpreter "$interp" --set-rpath ${stdenv.cc.cc.lib}/lib $d/bin/$f
      done
      patchelf --set-interpreter "$interp" \
        --set-rpath ${kaniToolchain}/lib:${stdenv.cc.cc.lib}/lib $d/bin/kani-compiler
      ln -s ${kaniToolchain} $d/toolchain
      # Fail the build if the toolchain is not the one the bundle was built with.
      want="$(cat $d/rustc-version)"
      got="$(${kaniToolchain}/bin/rustc --version)"
      [ "$want" = "$got" ] || { echo "rustc mismatch: bundle wants '$want', got '$got'"; exit 1; }
      runHook postInstall
    '';
  };
in
rustPlatform.buildRustPackage {
  pname = "kani";
  inherit version cargoHash;
  src = fetchCrate {
    pname = "kani-verifier";
    inherit version;
    hash = srcHash;
  };
  doCheck = false;
  nativeBuildInputs = [ makeWrapper ];
  # goto-cc runs a C preprocessor, hence gcc; the driver calls cargo and rustc.
  postInstall = ''
    for b in kani cargo-kani; do
      wrapProgram $out/bin/$b --set KANI_HOME ${home} --prefix PATH : ${lib.makeBinPath [ kaniToolchain gcc ]}
    done
  '';
  passthru = { inherit home; };
  meta = {
    description = "Bit-precise bounded model checker for Rust";
    license = with lib.licenses; [
      mit
      asl20
    ];
    platforms = [ "x86_64-linux" ];
  };
}
