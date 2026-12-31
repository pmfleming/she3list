# The lens's own command, built from this repository, so that the checks and CI
# can run without a Rust toolchain of their own.
#
# It is a member of the workspace at the root, whose lock file and Turso patch it
# needs. The other members are left out, so that editing them builds nothing here.
{
  lib,
  formats,
  rustPlatform,
  makeWrapper,
  rust,
}:
let
  root = ../../../..;
  manifest = lib.importTOML (root + "/Cargo.toml");
  # The same manifest with the lens as its only members, and without the profiles,
  # which name packages that are not there.
  alone = (formats.toml { }).generate "Cargo.toml" (
    removeAttrs manifest [ "profile" ]
    // {
      workspace = manifest.workspace // {
        members = [ "lenses/tv/crates/*" ];
      };
    }
  );
in
rustPlatform.buildRustPackage {
  pname = "tv";
  version = "0.1.0";
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.lock")
      (root + "/lenses/tv/crates")
      (root + "/daemons/clip/vendor")
    ];
  };
  postUnpack = "cp ${alone} source/Cargo.toml";
  cargoLock.lockFile = root + "/Cargo.lock";
  cargoBuildFlags = [
    "-p"
    "tv"
  ];
  # It only writes requests here, so a quick build matters more than speed.
  buildType = "debug";
  # It asks Cargo about the workspace. A Cargo on the caller's path comes first.
  nativeBuildInputs = [ makeWrapper ];
  postInstall = "wrapProgram $out/bin/tv --suffix PATH : ${rust}/bin";
  # The tests start Cargo and Nix, which a build sandbox does not have.
  doCheck = false;
}
