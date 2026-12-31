# The one Rust toolchain for builds, checks and developer shells.
#
# The version comes from rust-toolchain.toml, which rustup reads too. The
# binaries come from rust-overlay, because nixpkgs lags behind stable Rust; the
# package set's own rustc is never used. To upgrade, change the channel and run
# `nix flake update rust-overlay`.
{ rust-overlay }:
pkgs:
let
  file = ../../rust-toolchain.toml;
  expected = (builtins.fromTOML (builtins.readFile file)).toolchain.channel;
  bin = rust-overlay.lib.mkRustBin { } pkgs;
  rust = bin.fromRustupToolchainFile file;
in
assert pkgs.lib.assertMsg (
  pkgs.stdenv.hostPlatform.system == "x86_64-linux"
) "Shelllist supports x86_64-linux (primarily modern Intel/AMD PCs) only";
{
  inherit expected rust;
  rustPlatform = pkgs.makeRustPlatform {
    rustc = rust;
    cargo = rust;
  };
  packages = [ rust ];
  # Coverage tools of the same release: LLVM reads only its own profile format.
  # Apart from `rust`, so that builds do not depend on them.
  coverageTools = "${bin.stable.${expected}.llvm-tools}/lib/rustlib/x86_64-unknown-linux-gnu/bin";
  check = pkgs.runCommand "shelllist-toolchain-${expected}" { nativeBuildInputs = [ rust ]; } ''
    mkdir -p $out
    rustc -Vv | tee $out/rustc.txt
    cargo -Vv | tee $out/cargo.txt
    rustfmt --version | tee $out/rustfmt.txt
    cargo-clippy --version | tee $out/clippy.txt
    test "$(rustc --version | cut -d ' ' -f 2)" = '${expected}'
    test "$(cargo --version | cut -d ' ' -f 2)" = '${expected}'
  '';
}
