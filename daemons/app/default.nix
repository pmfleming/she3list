{
  self,
  pkgs,
  nixpkgs,
  system,
  buildRustPackage,
  ...
}:
{
  packages.default = buildRustPackage {
    pname = "app-daemon";
    version = "0.1.0";
    cargoPackages = [ "app-daemon" ];
    members = [
      "daemons/app"
      "api/app"
    ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./tests
      ./benches
      ../../api/app
    ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    nativeCheckInputs = [
      pkgs.bash
      pkgs.coreutils
      pkgs.dbus
    ];
    postInstall = ''
      install -Dm644 ${./packaging/systemd/app-daemon.service} $out/share/systemd/user/app-daemon.service
      install -Dm644 ${./packaging/dbus/org.laufan.AppDaemon.service} \
        $out/share/dbus-1/services/org.laufan.AppDaemon.service
      substituteInPlace \
        $out/share/systemd/user/app-daemon.service \
        $out/share/dbus-1/services/org.laufan.AppDaemon.service \
        --replace-fail @out@ $out
    '';
    postFixup = ''
      wrapProgram $out/bin/app-daemon \
        --prefix PATH : ${
          pkgs.lib.makeBinPath [
            pkgs.coreutils
            pkgs.gtk3
            pkgs.util-linux
            pkgs.systemd
            pkgs.uwsm
            pkgs.xdg-terminal-exec
          ]
        }
    '';
    meta = {
      description = "Application catalog and activation daemon for Shelllist";
      mainProgram = "app-daemon";
      platforms = [ system ];
    };
  };

  nixosModules.default = import ./packaging/nixos.nix;

  checks.modules =
    let
      cfg =
        (nixpkgs.lib.nixosSystem {
          inherit system;
          modules = [
            self.nixosModules.default
            { services.app-daemon.resources.enableRaplAccess = true; }
          ];
        }).config;
    in
    assert nixpkgs.lib.hasInfix "chmod 0440" cfg.services.udev.extraRules;
    assert nixpkgs.lib.hasInfix "chgrp video" cfg.services.udev.extraRules;
    assert !(nixpkgs.lib.hasInfix "ATTR{enabled}" cfg.services.udev.extraRules);
    pkgs.runCommand "app-daemon-module-contract" { } "touch $out";
}
