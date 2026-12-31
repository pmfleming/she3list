# The lens's own command, built from this repository, so that the checks and CI
# can run without a Rust toolchain of their own.
{
  lib,
  rustPlatform,
  makeWrapper,
  rust,
}:
rustPlatform.buildRustPackage {
  pname = "tv";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../Cargo.lock
      ../../crates
    ];
  };
  cargoLock.lockFile = ../../Cargo.lock;
  cargoBuildFlags = [ "-p" "tv" ];
  # It only writes requests here, so a quick build matters more than speed.
  buildType = "debug";
  # It asks Cargo about the workspace. A Cargo on the caller's path comes first.
  nativeBuildInputs = [ makeWrapper ];
  postInstall = "wrapProgram $out/bin/tv --suffix PATH : ${rust}/bin";
  # The tests start Cargo and Nix, which a build sandbox does not have.
  doCheck = false;
}
