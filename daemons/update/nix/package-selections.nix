# Resolve exact selected derivations, preserving their own dependency closures.
# importSource is injectable for offline fixtures; production imports immutable
# Nixpkgs source paths with the host's platform/configuration.
{ selections, system, config ? { }, importSource ? null }:
let
  get = path: value: builtins.foldl' (set: name: builtins.getAttr name set) value path;
in
builtins.listToAttrs (map (selection:
  let
    # Resolve the locked reference before inspecting the source. A raw store
    # path from JSON is not accessible in pure evaluation: pathExists would
    # return false and incorrectly send Nixpkgs through the flake-output branch.
    flake = builtins.getFlake selection.source_flake_ref;
    sourcePath = flake.outPath;
    source = if importSource != null then importSource selection.source_path
      else if builtins.pathExists (sourcePath + "/pkgs/top-level/default.nix")
      then import sourcePath { inherit system config; }
      else flake;
    package = get selection.attribute source;
  in {
    name = selection.package;
    value = assert selection.architecture == system;
      assert package.version == selection.version;
      assert package.drvPath == selection.derivation;
      package // { passthru = (package.passthru or { }) // { updatePackageId = selection.package; }; };
  }
) selections)
