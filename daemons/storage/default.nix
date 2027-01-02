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
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./tests
      ../../api/storage
    ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    nativeCheckInputs = [
      pkgs.dbus
      pkgs.git
    ];
    postFixup = ''
      wrapProgram $out/bin/storage-daemon --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.git ]}
    '';
    meta = {
      mainProgram = "storage-daemon";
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
