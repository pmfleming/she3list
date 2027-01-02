# Source tree for building selected workspace members in Nix.
#
# Cargo refuses to load a workspace with a missing member, and `--locked`
# refuses a lockfile that no longer matches the members. Every member is
# therefore present, but only the selected ones carry their real sources. The
# others are crane stubs generated from their manifests, so editing one daemon
# does not rebuild the rest.
{
  pkgs,
  craneLib,
  root,
}:
let
  inherit (pkgs) lib;
  inherit (lib) fileset;
  # The daemons link these. shelllist-local-build is a tool, not a library, and
  # stays a stub unless a package selects it.
  frameworkMembers = map (name: "framework/crates/${name}") [
    "shelllist-daemon-core"
    "shelllist-daemon-tokio"
    "shelllist-hyprland"
    "shelllist-search"
  ];
  # Third-party crates that are not as released; see daemons/bt/vendor/README.md.
  vendor = root + "/daemons/bt/vendor";
  manifests = folder: fileset.fileFilter (file: file.name == "Cargo.toml") (root + "/${folder}");
in
rec {
  # Changes only when a manifest or the lockfile changes.
  dummy = craneLib.mkDummySrc {
    src = fileset.toSource {
      inherit root;
      fileset = fileset.unions [
        (root + "/Cargo.toml")
        (root + "/Cargo.lock")
        (manifests "api")
        (manifests "framework")
        (fileset.difference (manifests "daemons") vendor)
        (manifests "store")
        (manifests "ui")
        (manifests "lenses/tv/crates")
      ];
    };
    # Registry crates compile against these patched crates, so the dependency
    # build needs their real public API rather than stubs.
    extraDummyScript = ''
      mkdir -p $out/daemons/bt
      cp -R --no-preserve=mode ${vendor} $out/daemons/bt/vendor
    '';
  };

  # `members` are the repository-relative directories that `files` replaces.
  # Files outside those directories are copied on top as they are.
  source =
    {
      members,
      files,
    }:
    let
      selected = lib.unique (frameworkMembers ++ members);
      real = fileset.toSource {
        inherit root;
        fileset = fileset.unions (
          [
            (root + "/Cargo.toml")
            (root + "/Cargo.lock")
            files
          ]
          ++ map (member: root + "/${member}") frameworkMembers
        );
      };
    in
    # The name must match the stub tree: Cargo fingerprints include the
    # directory that Nix unpacks to.
    pkgs.runCommand dummy.name { } ''
      cp -R --no-preserve=mode ${dummy} $out
      cd $out
      rm -rf ${lib.escapeShellArgs selected}
      cp -R ${real}/. $out/
      chmod -R u+w $out
    '';
}
