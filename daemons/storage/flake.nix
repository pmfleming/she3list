{
  description = "Bounded storage inventory and shutdown cleanup for Shelllist";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  inputs.daemonFramework = {
    url = "git+file:../daemon-framework";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  outputs =
    {
      self,
      nixpkgs,
      daemonFramework,
    }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      package = daemonFramework.lib.buildRustPackage pkgs {
        pname = "storage-daemon";
        version = "0.1.0";
        src = pkgs.lib.fileset.toSource {
          root = ./.;
          fileset = pkgs.lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./src
            ./tests
          ];
        };
        cargoLock.lockFile = ./Cargo.lock;
        postUnpack = ''
          cp -R --no-preserve=mode ${daemonFramework.lib.daemonSource pkgs} "$(dirname "$sourceRoot")/daemon-framework"
        '';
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
    in
    {
      packages.${system}.default = package;
      apps.${system}.default = {
        type = "app";
        program = "${package}/bin/storage-daemon";
      };
      checks.${system}.default = package;
      nixosModules.default = import ./nix/module.nix;
      devShells.${system}.default = pkgs.mkShell {
        packages = (daemonFramework.lib.toolchain pkgs).packages ++ [
          pkgs.git
          pkgs.dbus
        ];
      };
    };
}
