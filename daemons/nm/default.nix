{
  self,
  pkgs,
  nixpkgs,
  system,
  buildRustPackage,
  ...
}:
let
  sources = pkgs.lib.fileset.unions [
    ./Cargo.toml
    ./.cargo/config.toml
    ./build.rs
    ./src
    ./test_support
    ./config
    ./data
    ./packaging/systemd/nm-cast-policy.service
    ./packaging/systemd/nm-daemon.service
    ./tests/arguments.rs
    ./tests/debug_logs.rs
    ./tests/lost_bus.rs
    ./tests/startup_signal.rs
    ./tests/support
    ../../api/nm
  ];
  nmDaemon = buildRustPackage {
    pname = "nm-daemon";
    version = "0.1.0";
    cargoPackages = [ "nm-daemon" ];
    members = [
      "daemons/nm"
      "api/nm"
    ];
    files = sources;
    # Cargo reads .cargo/config.toml from the directory it is started in, which
    # here is the workspace root, so the serial test setting is repeated.
    checkFlags = [ "--test-threads=1" ];
    nativeBuildInputs = with pkgs; [ pkg-config ];
    nativeCheckInputs = [ pkgs.dbus ];
    postInstall = ''
      install -Dm644 ${./packaging/systemd/nm-daemon.service} $out/share/systemd/user/nm-daemon.service
      install -Dm644 ${./packaging/systemd/nm-cast-policy.service} \
        $out/lib/systemd/system/nm-cast-policy.service
      install -Dm644 ${./packaging/dbus/org.laufan.NmCastPolicy.conf} \
        $out/share/dbus-1/system.d/org.laufan.NmCastPolicy.conf
      install -Dm755 ${./packaging/NetworkManager/90-nm-cast-policy} \
        $out/lib/NetworkManager/dispatcher.d/90-nm-cast-policy
      substituteInPlace $out/lib/systemd/system/nm-cast-policy.service \
        --replace-fail @out@ $out \
        --replace-fail @nft@ ${pkgs.nftables}/bin/nft
      substituteInPlace $out/lib/NetworkManager/dispatcher.d/90-nm-cast-policy \
        --replace-fail @out@ $out
      patchShebangs $out/lib/NetworkManager/dispatcher.d/90-nm-cast-policy
      substituteInPlace $out/share/systemd/user/nm-daemon.service \
        --replace-fail @out@ $out
    '';
    meta = {
      description = "The network daemon of the shell, and its command line";
      mainProgram = "nm-daemon";
      license = pkgs.lib.licenses.mit;
      platforms = [ system ];
    };
  };
  # What the tests in virtual machines ask the daemon with, over its socket.
  testCaller = buildRustPackage {
    pname = "nm-test-caller";
    version = "0.1.0";
    cargoPackages = [ "nm-daemon" ];
    members = [
      "daemons/nm"
      "api/nm"
    ];
    files = sources;
    # What the daemon is made of is built already.
    inherit (nmDaemon) cargoArtifacts;
    cargoBuildFlags = [
      "--example"
      "nm-test-caller"
    ];
    nativeBuildInputs = with pkgs; [ pkg-config ];
    nativeCheckInputs = [ pkgs.dbus ];
    doCheck = false;
    installPhaseCommand = "install -Dm755 target/release/examples/nm-test-caller -t $out/bin";
  };
  targets = {
    minimum =
      assert pkgs.lib.assertMsg (
        pkgs.networkmanager.version == "1.56.0"
      ) "Update the minimum NM compatibility policy explicitly when changing Nixpkgs";
      pkgs.networkmanager;
    stable = self.packages.${system}.networkmanagerStable;
    development = self.packages.${system}.networkmanagerDevelopment;
  };
  compatibility = builtins.listToAttrs (
    pkgs.lib.concatMap (
      target:
      map
        (backend: {
          name = "compat-${target}-${backend}";
          value = import ./nix/tests/compatibility.nix {
            inherit
              self
              pkgs
              testCaller
              target
              backend
              ;
            nmPackage = targets.${target};
          };
        })
        [
          "wpa_supplicant"
          "iwd"
        ]
    ) (builtins.attrNames targets)
  );
in
{
  packages = {
    default = nmDaemon;
    networkmanagerStable = import ./nix/networkmanager.nix { inherit pkgs; };
    networkmanagerDevelopment = import ./nix/networkmanager.nix {
      inherit pkgs;
      development = true;
    };
    upgradePreflight = pkgs.writeShellApplication {
      name = "nm-daemon-upgrade-preflight";
      runtimeInputs = [ pkgs.networkmanager ];
      text = ''
        exec ${pkgs.python3}/bin/python3 ${./tools/nm-upgrade-preflight.py} "$@"
      '';
    };
    connectParityProbe = pkgs.writeShellApplication {
      name = "nm-daemon-connect-parity-probe";
      runtimeInputs = [
        pkgs.coreutils
        pkgs.gawk
        pkgs.networkmanager
        nmDaemon
      ];
      checkPhase = ''
        runHook preCheck
        ${pkgs.stdenv.shellDryRun} "$target"
        ${pkgs.shellcheck}/bin/shellcheck --exclude=SC2016 "$target"
        runHook postCheck
      '';
      text = builtins.readFile ./tools/connect-parity-probe.sh;
      meta = {
        description = "Compare nm-daemon and nmcli Wi-Fi connection behavior for visible networks";
        mainProgram = "nm-daemon-connect-parity-probe";
        platforms = [ system ];
      };
    };
  };

  nixosModules.default = import ./nix/nixos.nix { inherit self; };
  nixosModules.discovery = import ./nix/discovery.nix;
  nixosModules.networkManager = import ./nix/nixos-networkmanager.nix { inherit self; };

  checks =
    compatibility
    // builtins.listToAttrs (map (target: {
      name = "credential-storage-${target}";
      value = import ./nix/tests/credential-storage.nix {
        inherit pkgs;
        nmPackage = targets.${target};
      };
    }) (builtins.attrNames targets))
    // builtins.listToAttrs (map (target: {
      name = "credential-writer-${target}";
      value = import ./nix/tests/credential-storage.nix {
        inherit pkgs;
        nmPackage = targets.${target};
        daemonPackage = self.packages.${system}.default;
        inherit testCaller;
      };
    }) (builtins.attrNames targets))
    // {
      networkManagerModule = import ./nix/tests/networkmanager-module.nix { inherit self pkgs nixpkgs; };
      discoveryModule = let
        evaluate = settings: (nixpkgs.lib.nixosSystem {
          inherit system;
          modules = [ self.nixosModules.discovery settings ];
        }).config;
        enabled = evaluate { services.nm-daemon.discovery.enable = true; };
        disabled = evaluate { };
        custom = evaluate { services.nm-daemon.discovery = {
          enable = true; openFirewall = false; multicastDNS = "true"; defaultMdns = -1;
        }; };
      in assert enabled.networking.networkmanager.dns == "systemd-resolved";
      assert enabled.networking.networkmanager.connectionConfig."connection.mdns" == 0;
      assert enabled.services.resolved.settings.Resolve.MulticastDNS == "resolve";
      assert builtins.elem 5353 enabled.networking.firewall.allowedUDPPorts;
      assert !disabled.services.resolved.enable;
      assert !(builtins.elem 5353 custom.networking.firewall.allowedUDPPorts);
      assert custom.services.resolved.settings.Resolve.MulticastDNS == "true";
      assert custom.networking.networkmanager.connectionConfig."connection.mdns" == -1;
      pkgs.runCommand "nm-discovery-module-contract" { } "touch $out";
      castPolicy = import ./nix/tests/cast-policy.nix { inherit self pkgs; };
      enterprise = import ./nix/tests/enterprise.nix { inherit self pkgs testCaller; };
      migration = import ./nix/tests/migration.nix { inherit self pkgs; };
      upgradePreflight = pkgs.runCommand "nm-upgrade-preflight-tests" { } ''
        mkdir -p tools/tests
        cp ${./tools/nm-upgrade-preflight.py} tools/nm-upgrade-preflight.py
        cp ${./tools/tests/test_nm_upgrade_preflight.py} tools/tests/test_nm_upgrade_preflight.py
        ${pkgs.python3}/bin/python3 -B -m unittest discover -s tools/tests -v
        touch $out
      '';
    };
}
