{
  self,
  pkgs,
  nixpkgs,
  system,
  buildRustPackage,
  ...
}:
# `pkgs` here carries the newer BlueZ, PipeWire and WirePlumber set that
# bt-daemon is tested with; see the root flake.
{
  packages.default = buildRustPackage {
    pname = "bt-daemon";
    version = "0.1.0";
    cargoPackages = [ "bt-daemon" ];
    members = [
      "daemons/bt"
      "api/bt"
    ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./packaging/systemd/bt-daemon.service
      ./test_support
      ./tests/in_process
      ./tests/startup_signal.rs
      ./tests/wire_text
      ../../api/bt
    ];
    nativeBuildInputs = with pkgs; [
      llvmPackages.libclang
      pkg-config
    ];
    nativeCheckInputs = [ pkgs.dbus ];
    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
    BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.stdenv.cc.libc.dev}/include";
    buildInputs = with pkgs; [
      dbus
      pipewire
    ];
    postInstall = ''
      install -Dm644 ${./packaging/systemd/bt-daemon.service} $out/share/systemd/user/bt-daemon.service
      install -Dm644 ${./packaging/dbus/org.laufan.BluetoothDaemon.service} \
        $out/share/dbus-1/services/org.laufan.BluetoothDaemon.service
      install -Dm644 ${./packaging/systemd/bt-rssi-helper.service} \
        $out/lib/systemd/system/bt-rssi-helper.service
      install -Dm644 ${./packaging/dbus/org.laufan.BluetoothRssiHelper.conf} \
        $out/share/dbus-1/system.d/org.laufan.BluetoothRssiHelper.conf
      install -Dm644 ${./packaging/dbus/org.laufan.BluetoothRssiHelper.service} \
        $out/share/dbus-1/system-services/org.laufan.BluetoothRssiHelper.service
      install -Dm644 ${./packaging/polkit/org.laufan.bt-daemon.rssi.policy} \
        $out/share/polkit-1/actions/org.laufan.bt-daemon.rssi.policy
      substituteInPlace \
        $out/share/systemd/user/bt-daemon.service \
        $out/share/dbus-1/services/org.laufan.BluetoothDaemon.service \
        $out/lib/systemd/system/bt-rssi-helper.service \
        $out/share/dbus-1/system-services/org.laufan.BluetoothRssiHelper.service \
        --replace-fail @out@ $out
    '';
    meta = {
      description = "BlueZ policy and bt-api daemon for Shelllist";
      mainProgram = "bt-daemon";
      platforms = [ system ];
    };
  };

  nixosModules.rssi-helper = import ./nix/rssi-helper.nix self;
  nixosModules.audio-stack = import ./nix/audio-stack.nix self;

  checks.runtime-versions =
    let
      host =
        enabled:
        (nixpkgs.lib.nixosSystem {
          inherit system;
          modules = [
            self.nixosModules.audio-stack
            { services.bt-daemon.audioStack.enable = enabled; }
          ];
        }).config;
      enabled = host true;
      disabled = host false;
    in
    assert pkgs.lib.versionAtLeast pkgs.bluez.version "5.87";
    assert pkgs.lib.versionAtLeast pkgs.pipewire.version "1.6.11";
    assert enabled.hardware.bluetooth.package == pkgs.bluez;
    assert enabled.services.pipewire.package == pkgs.pipewire;
    assert enabled.services.pipewire.wireplumber.package == pkgs.wireplumber;
    assert disabled.hardware.bluetooth.package == nixpkgs.legacyPackages.${system}.bluez;
    assert disabled.services.pipewire.package == nixpkgs.legacyPackages.${system}.pipewire;
    pkgs.runCommand "bt-runtime-versions" { } ''
      printf '%s\n' 'BlueZ ${pkgs.bluez.version}' 'PipeWire ${pkgs.pipewire.version}' \
        'WirePlumber ${pkgs.wireplumber.version}' > $out
    '';
}
