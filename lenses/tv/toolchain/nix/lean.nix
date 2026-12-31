# The official Lean release binary, patched to run from the Nix store.
#
# The release bundles its own clang, lld and C runtime objects, so only two
# things need fixing: the ELF interpreter of each program, and the interpreter
# that the bundled clang writes into the programs it links.
{
  lib,
  stdenv,
  fetchurl,
  patchelf,
  zstd,
  version,
  hash,
}:
stdenv.mkDerivation {
  pname = "lean4-bin";
  inherit version;
  src = fetchurl {
    url = "https://github.com/leanprover/lean4/releases/download/v${version}/lean-${version}-linux.tar.zst";
    inherit hash;
  };
  nativeBuildInputs = [
    patchelf
    zstd
  ];
  dontConfigure = true;
  dontBuild = true;
  dontStrip = true;
  dontPatchELF = true;
  dontPatchShebangs = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out
    cp -a . $out/
    interp="$(cat ${stdenv.cc}/nix-support/dynamic-linker)"
    for f in $out/bin/*; do
      if patchelf --print-interpreter "$f" >/dev/null 2>&1; then
        patchelf --set-interpreter "$interp" "$f"
      fi
    done
    # con-ron is linked against libgcc_s but ships without a search path.
    patchelf --set-rpath $out/lib $out/bin/con-ron
    # Lake and leanc both link with the bundled clang; make it write the store's ELF
    # interpreter instead of /lib64/ld-linux-x86-64.so.2.
    mv $out/bin/clang $out/bin/.clang-unwrapped
    cat > $out/bin/clang <<WRAP
    #!${stdenv.shell}
    exec $out/bin/.clang-unwrapped -Wno-unused-command-line-argument -Wl,--dynamic-linker=$interp "\$@"
    WRAP
    chmod +x $out/bin/clang
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    $out/bin/lean --version | grep -F "version ${version}"
    $out/bin/lake --version
    { $out/bin/leanchecker --help 2>&1 || true; } | grep -F usage
  '';
  meta = {
    description = "Lean 4 theorem prover (official release binary)";
    license = lib.licenses.asl20;
    platforms = [ "x86_64-linux" ];
  };
}
