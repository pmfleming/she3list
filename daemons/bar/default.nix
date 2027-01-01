{
  self,
  pkgs,
  nixpkgs,
  system,
  buildRustPackage,
  ...
}:
let
  managedHypridle = self.lib.mkManagedHypridle pkgs.hypridle;
  locationGeoclue = self.lib.mkLocationGeoclue (pkgs.geoclue2.override { withDemoAgent = true; });
  serviceSpecs = import ./packaging/service-specs.nix;
  standaloneServices = import ./packaging/session-services.nix {
    lib = pkgs.lib;
    idleConfig = "%h/.config/hypr/hypridle.conf";
    cfg = {
      package = "@out@";
      target = "graphical-session.target";
      displays.enable = false;
      suspend.enable = false;
      media.youtubeMetadata.enable = false;
    };
  };
  unitFiles = pkgs.lib.mapAttrs (
    name: unit: pkgs.writeText "${name}.service" ((import ./packaging/render-unit.nix pkgs.lib) unit)
  ) standaloneServices;
  activationFiles = pkgs.lib.listToAttrs (
    pkgs.lib.concatMap (
      name:
      map
        (bus: {
          name = "${bus}.service";
          value = pkgs.writeText "${bus}.service" "[D-BUS Service]\nName=${bus}\nExec=@out@/bin/${name} daemon\nSystemdService=${name}.service\n";
        })
        (
          pkgs.lib.optional (serviceSpecs.${name} ? bus) serviceSpecs.${name}.bus
          ++ serviceSpecs.${name}.aliases
        )
    ) (builtins.attrNames serviceSpecs)
  );
  sessionUnits = pkgs.runCommand "bar-session-unit-templates" { } ''
    ${pkgs.lib.concatStringsSep "\n" (
      pkgs.lib.mapAttrsToList (
        name: file: "install -Dm644 ${file} $out/share/systemd/user/${name}.service"
      ) unitFiles
    )}
    ${pkgs.lib.concatStringsSep "\n" (
      pkgs.lib.mapAttrsToList (
        name: file: "install -Dm644 ${file} $out/share/dbus-1/services/${name}"
      ) activationFiles
    )}
  '';
  barDaemon = buildRustPackage {
    pname = "bar-daemon";
    version = "0.1.0";
    # One output holds the five session daemons, the battery helper and the
    # location daemon, and they are compiled together as they always were.
    cargoPackages = [
      "bar-daemon"
      "bar-activity"
      "bar-audio-native"
      "bar-battery-helper"
      "bar-battery-helper-api"
      "bar-compositor"
      "bar-daemon-core"
      "bar-location-api"
      "bar-location-daemon"
      "bar-native-api"
      "bar-notification"
      "bar-power"
      "bar-power-events"
      "bar-sharing-native"
      "bar-status"
    ];
    # The update worker is a test-only dependency for real
    # publisher/reader checks; bar also links its session and status crates.
    members = [
      "api/app"
      "api/bar"
      "daemons/bar"
      "daemons/update"
    ];
    files = pkgs.lib.fileset.unions [
      ./Cargo.toml
      ./src
      ./crates
      ./tests
      ./test_support
      ./tools/agenda-turso-contract
      ./protocols
      ./packaging/systemd
      ./packaging/dbus
      ./packaging/polkit
      ./packaging/licenses
      ./docs/activity.example.json
      ../update/Cargo.toml
      ../update/build.rs
      ../update/src
      ../update/crates
      ../update/tests
      ../update/scripts
      ../update/nix
      ../../api/app
      ../../api/bar
    ];
    nativeBuildInputs = [
      pkgs.makeWrapper
      pkgs.pkg-config
      pkgs.llvmPackages.libclang
    ];
    buildInputs = [
      pkgs.pipewire
      pkgs.systemd
    ];
    nativeCheckInputs = [
      pkgs.binutils
      pkgs.dbus
      pkgs.pipewire
    ];
    HYPRIDLE_TEST_BIN = "${managedHypridle}/bin/hypridle";
    LOCATION_GEOCLUE_AGENT = "${locationGeoclue}/libexec/geoclue-2.0/demos/agent";
    cargoTestFlags = [ "--all-targets" ];
    checkFlags = [ "--include-ignored" ];
    # Qualify the exact packaged Turso/Syscall build in private temporary
    # storage, including durable restart and logical backup restoration.
    postCheck = ''
      cargo run --offline --locked --release -p bar-daemon-core --bin agenda-turso-contract
    '';
    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
    BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.stdenv.cc.libc.dev}/include";
    postFixup = ''
      wrapProgram $out/bin/bar-daemon --prefix PATH : ${
        pkgs.lib.makeBinPath [
          pkgs.brightnessctl
          pkgs.systemd
        ]
      }
      wrapProgram $out/bin/power-daemon --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.systemd ]}
      wrapProgram $out/bin/bar-battery-helper --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.systemd ]}
      wrapProgram $out/bin/bar-location-daemon --set-default TZDIR ${pkgs.tzdata}/share/zoneinfo
    '';
    postInstall = ''
      install -Dm644 daemons/bar/protocols/hyprland-lock-notify-v1.xml \
        $out/share/licenses/bar-daemon/hyprland-lock-notify-v1.xml
      install -Dm644 daemons/bar/protocols/ext-idle-notify-v1.xml \
        $out/share/licenses/bar-daemon/ext-idle-notify-v1.xml
      install -Dm644 daemons/bar/packaging/licenses/CDLA-Permissive-2.0.txt \
        $out/share/licenses/bar-daemon/CDLA-Permissive-2.0.txt
      install -Dm644 daemons/bar/packaging/licenses/ODbL-1.0.txt $out/share/licenses/bar-daemon/ODbL-1.0.txt
      install -Dm644 daemons/bar/packaging/licenses/timezone-boundaries.md $out/share/licenses/bar-daemon/timezone-boundaries.md
      cp -r --no-preserve=mode ${sessionUnits}/share/systemd $out/share/
      cp -r --no-preserve=mode ${sessionUnits}/share/dbus-1 $out/share/
      substituteInPlace $out/share/systemd/user/*.service $out/share/dbus-1/services/*.service --replace-fail @out@ $out
    '';
    meta = {
      description = "Status, policy, and action daemon for a Quickshell desktop bar";
      mainProgram = "bar-daemon";
      license = with pkgs.lib.licenses; [
        mit
        odbl
      ];
      platforms = [ system ];
    };
  };
in
{
  # Daemon-owned idle integration: one patch set for runtime and tests.
  lib.mkManagedHypridle = import ./packaging/hypridle;
  lib.mkLocationGeoclue = import ./packaging/geoclue;

  packages = {
    default = barDaemon;
    inherit sessionUnits;
    batteryIntegration = import ./packaging/battery-integration.nix {
      inherit pkgs;
      package = barDaemon;
    };
    locationIntegration = pkgs.runCommand "bar-location-integration" { } ''
      install -Dm644 ${./packaging/dbus/org.laufan.LocationTimezone.conf} \
        $out/share/dbus-1/system.d/org.laufan.LocationTimezone.conf
      install -Dm644 ${./packaging/polkit/org.laufan.location-timezone.policy} \
        $out/share/polkit-1/actions/org.laufan.location-timezone.policy
    '';
    inherit managedHypridle locationGeoclue;
  };

  nixosModules.default = import ./packaging/nixos.nix self;
  homeManagerModules.default = import ./packaging/home-manager.nix self;
  nixosModules.location-timezone =
    { lib, pkgs, ... }:
    {
      imports = [ ./packaging/location-timezone.nix ];
      services.location-timezone.package = lib.mkDefault self.packages.${pkgs.system}.default;
      services.location-timezone.integrationPackage =
        lib.mkDefault
          self.packages.${pkgs.system}.locationIntegration;
    };

  checks.modules = import ./packaging/module-check.nix {
    inherit
      self
      nixpkgs
      system
      pkgs
      ;
  };
}
