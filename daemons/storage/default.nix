{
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
    members = [ "daemons/storage" ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./tests
    ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    nativeCheckInputs = [
      pkgs.git
      pkgs.dbus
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
}
