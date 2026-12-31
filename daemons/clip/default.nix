{
  pkgs,
  system,
  buildRustPackage,
  root,
  ...
}:
let
  satty = pkgs.satty.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ./packaging/satty-toolbar-layout.patch ];
  });
in
{
  packages.imageEditor = satty;
  packages.default = buildRustPackage {
    pname = "clip-daemon";
    version = "0.1.0";
    cargoPackages = [ "clip-daemon" ];
    members = [
      "daemons/clip"
      "api/clip"
    ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./tests
      ./test_support
      ./examples
      ./packaging/systemd
      ./packaging/dbus
      ./tools/turso-contract
      ./vendor
      ../../api/clip
      # Read by the test that rejects the retired clipboard engine.
      (root + "/flake.nix")
      ./default.nix
    ];
    nativeBuildInputs = [
      pkgs.makeWrapper
      pkgs.pkg-config
      pkgs.clang
    ];
    buildInputs = [ pkgs.dbus ];
    nativeCheckInputs = [ pkgs.dbus ];
    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
    # Include private large-frame tests; the native Quickshell probe is
    # excluded by its non-default feature and runs separately.
    checkFlags = [
      "--include-ignored"
      "--test-threads=1"
    ];
    postInstall = ''
      install -Dm644 ${./integrations/yazi/yank-to-clip-daemon.yazi/main.lua} \
        $out/share/yazi/plugins/yank-to-clip-daemon.yazi/main.lua
      substituteInPlace $out/share/yazi/plugins/yank-to-clip-daemon.yazi/main.lua \
        --replace-fail @out@ $out
      ${pkgs.lua}/bin/lua ${./integrations/yazi/test.lua} \
        $out/share/yazi/plugins/yank-to-clip-daemon.yazi/main.lua $out/bin/clip-daemon
      install -Dm644 ${./packaging/systemd/clip-daemon.service} \
        $out/share/systemd/user/clip-daemon.service
      install -Dm644 ${./packaging/dbus/org.laufan.ClipDaemon.service} \
        $out/share/dbus-1/services/org.laufan.ClipDaemon.service
      substituteInPlace $out/share/systemd/user/clip-daemon.service \
        $out/share/dbus-1/services/org.laufan.ClipDaemon.service \
        --replace-fail @out@ $out
    '';
    postFixup = ''
      wrapProgram $out/bin/clip-daemon --prefix PATH : ${
        pkgs.lib.makeBinPath [
          pkgs.coreutils
          pkgs.grim
          pkgs.slurp
          pkgs.hyprland
          pkgs.libnotify
          satty
          pkgs.xdg-utils
        ]
      }
    '';
    meta = {
      description = "Single-owner Wayland clipboard with embedded Turso history";
      mainProgram = "clip-daemon";
      platforms = [ system ];
      license = pkgs.lib.licenses.mit;
    };
  };
}
