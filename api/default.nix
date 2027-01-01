# One check for each protocol crate: its own tests, in a build of their own.
#
# They must not share a Cargo call with the daemon. Where a daemon speaks lines of JSON they
# switch on `serde_json/preserve_order`, and its own tests must run without it; see README.md. A new folder here gets its check without a change to this file.
{ lib, buildRustPackage }:
let
  folders = lib.attrNames (lib.filterAttrs (_: kind: kind == "directory") (builtins.readDir ./.));
  check =
    folder:
    buildRustPackage {
      pname = "${folder}-api-check";
      version = "0.1.0";
      cargoPackages = [ "${folder}-api" ];
      members = [ "api/${folder}" ];
      files = ./. + "/${folder}";
      installPhase = "touch $out";
    };
in
{
  checks = lib.listToAttrs (map (folder: lib.nameValuePair "${folder}-api" (check folder)) folders);
}
