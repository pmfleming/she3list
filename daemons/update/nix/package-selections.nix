# Resolve exact selected derivations, preserving their own dependency closures.
# importSource is injectable for offline fixtures; production imports immutable
# Nixpkgs source paths with the host's platform/configuration.
{ selections, system, config ? { }, importSource ? (path: import path { inherit system config; }) }:
let
  get = path: value: builtins.foldl' (set: name: builtins.getAttr name set) value path;
in
builtins.listToAttrs (map (selection:
  let
    package = get selection.attribute (importSource selection.source_path);
  in {
    name = selection.package;
    value = assert selection.architecture == system;
      assert package.version == selection.version;
      assert package.drvPath == selection.derivation;
      package // { passthru = (package.passthru or { }) // { updatePackageId = selection.package; }; };
  }
) selections)
