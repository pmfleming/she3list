{
  self,
  nixpkgs,
  pkgs,
  system,
  buildRustPackage,
  ...
}:
{
  packages.default = buildRustPackage {
    pname = "storage-daemon";
    version = "0.1.0";
    cargoPackages = [ "storage-daemon" ];
    members = [
      "daemons/storage"
      "api/storage"
    ];
    # The second one has what only the check in a virtual machine needs.
    outputs = [
      "out"
      "testSupport"
    ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./examples
      ./src
      ./tests
      ../../api/storage
    ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    nativeCheckInputs = [
      pkgs.dbus
      pkgs.git
    ];
    postInstall = ''
      client=$(find target -type f -path '*/release/examples/clean' -print -quit)
      install -D "$client" "$testSupport/bin/storage-clean"
    '';
    postFixup = ''
      wrapProgram $out/bin/storage-daemon --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.git ]}
    '';
    meta = {
      mainProgram = "storage-daemon";
      outputsToInstall = [ "out" ];
      platforms = [ system ];
    };
  };
  nixosModules.default = import ./nix/module.nix;

  # The daemon runs with the session and nowhere else, and nothing of an older one deletes.
  checks.module = import ./nix/module-check.nix {
    inherit
      self
      nixpkgs
      pkgs
      system
      ;
  };
  # Boots a virtual machine.
  checks.sessionEnd = import ./nix/session-end-check.nix { inherit self pkgs; };
}
