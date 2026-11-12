# Resolve exact selected derivations, preserving their own dependency closures.
# importSource is injectable for offline fixtures; production imports immutable
# Nixpkgs source paths with the host's platform/configuration.
{ selections, system, config ? { }, importSource ? null }:
let
  get = path: value: builtins.foldl' (set: name: builtins.getAttr name set) value path;
in
builtins.listToAttrs (map (selection:
  let
    source = if importSource != null then importSource selection.source_path
      else if builtins.pathExists (selection.source_path + "/pkgs/top-level/default.nix")
      then import selection.source_path { inherit system config; }
      else builtins.getFlake selection.source_flake_ref;
    package = get selection.attribute source;
  in {
    name = selection.package;
    value = assert selection.architecture == system;
      assert package.version == selection.version;
      assert package.drvPath == selection.derivation;
      package // { passthru = (package.passthru or { }) // { updatePackageId = selection.package; }; };
  }
) selections)
