{
  description = "she3list: a desktop shell for Hyprland, its daemons and their framework";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  # Only bt-daemon uses this: a newer, coherent BlueZ/PipeWire/WirePlumber set.
  inputs.runtimeNixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # Supplies the Rust release named in rust-toolchain.toml.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  inputs.crane.url = "github:ipetkov/crane/47b6b27ed9a3a9181415e4367d0c30ab2a0e0250";

  # Each daemon keeps its own expressions in daemons/<name>/default.nix. An
  # output called `default` there is published as `<name>-daemon`, and any other
  # output as `<name>-<output>`: for example `bt-daemon` and `bt-rssi-helper`.
  #
  # Every package selects its crates with `-p` (see
  # framework/nix/build-rust-package.nix), so features do not leak between
  # daemons. Do the same outside Nix: `cargo build --release -p bt-daemon`.
  outputs =
    inputs@{
      nixpkgs,
      runtimeNixpkgs,
      crane,
      rust-overlay,
      ...
    }:
    let
      inherit (nixpkgs) lib;
      system = "x86_64-linux";
      root = ./.;
      pkgs = nixpkgs.legacyPackages.${system};
      audioPkgs = pkgs.extend (
        _final: _prev: {
          inherit (runtimeNixpkgs.legacyPackages.${system}) bluez pipewire wireplumber;
        }
      );

      toolchainFor = import ./framework/nix/toolchain.nix { inherit rust-overlay; };

      framework = import ./framework {
        inherit
          nixpkgs
          crane
          toolchainFor
          system
          pkgs
          root
          ;
      };

      daemonPackageSets = {
        app = pkgs;
        bar = pkgs;
        bt = audioPkgs;
        clip = pkgs;
        nm = pkgs;
        storage = pkgs;
        update = pkgs;
      };
      daemons = lib.mapAttrs (
        name: pkgs:
        import (./daemons + "/${name}") {
          inherit
            nixpkgs
            pkgs
            system
            root
            ;
          inherit (framework) buildersFor;
          inherit (framework.buildersFor pkgs) buildRustPackage;
          inherit (framework.packages) localBuild;
          self = views.${name};
        }
      ) daemonPackageSets;
      # What a daemon's own modules and checks see as their flake.
      views = lib.mapAttrs (_: daemon: {
        inherit inputs;
        packages.${system} = daemon.packages;
        lib = daemon.lib or { };
        nixosModules = daemon.nixosModules or { };
      }) daemons;

      publish =
        output:
        lib.concatMapAttrs (
          name: daemon:
          lib.mapAttrs' (
            key: value:
            lib.nameValuePair (if key == "default" then "${name}-daemon" else "${name}-${key}") value
          ) (daemon.${output} or { })
        ) daemons;

      api = import ./api {
        inherit lib;
        inherit (framework.buildersFor pkgs) buildRustPackage;
      };

      ui = import ./ui {
        inherit pkgs;
        inherit (framework) toolchain;
        inherit (framework.buildersFor pkgs) craneLib buildRustPackage;
        appDaemon = daemons.app.packages.default;
      };

      packages =
        framework.packages
        // publish "packages"
        // ui.packages
        // {
          default = ui.packages.shell;
        };

      app = package: {
        type = "app";
        program = lib.getExe package;
      };
    in
    {
      packages.${system} = packages;

      lib = lib.mapAttrs (_: daemon: daemon.lib) (lib.filterAttrs (_: daemon: daemon ? lib) daemons) // {
        toolchain = toolchainFor;
      };

      nixosModules = publish "nixosModules";
      homeManagerModules = publish "homeManagerModules";

      # Some `nm-*` checks boot virtual machines. Build a check by name unless
      # you mean to run them all.
      checks.${system} =
        framework.checks
        // publish "checks"
        // api.checks
        // ui.checks
        // {
          inherit (packages)
            app-daemon
            bar-daemon
            bar-locationGeoclue
            bt-daemon
            clip-daemon
            gallery
            localBuild
            nm-connectParityProbe
            nm-daemon
            shell
            storage-daemon
            update-daemon
            ;
        };

      apps.${system} = lib.genAttrs [
        "app-daemon"
        "bar-daemon"
        "bt-daemon"
        "clip-daemon"
        "hyprlandAcceptance"
        "localBuild"
        "nm-connectParityProbe"
        "nm-daemon"
        "storage-daemon"
      ] (name: app packages.${name});

      formatter.${system} = pkgs.nixfmt-tree;

      devShells.${system} =
        let
          basePkgs = pkgs;
          shell =
            {
              pkgs,
              extraPackages ? [ ],
              env ? { },
            }:
            pkgs.mkShell (
              env
              // {
                packages =
                  framework.toolchain.packages
                  ++ (with pkgs; [
                    binutils
                    brightnessctl
                    cargo-audit
                    cargo-deny
                    cargo-machete
                    cargo-mutants
                    cargo-shear
                    clang
                    dbus
                    gawk
                    git
                    jq
                    just
                    llvmPackages.libclang
                    llvmPackages.llvm
                    pipewire
                    pkg-config
                    python3
                    python3Packages.diff-cover
                    systemd
                    util-linux
                  ])
                  ++ [
                    (basePkgs.callPackage ./framework/nix/cargo-llvm-cov.nix { })
                    # Its window links PipeWire through Qt. Built against the audio
                    # stack of `bt`, it would compile all of Qt WebEngine.
                    basePkgs.heaptrack
                  ]
                  ++ extraPackages;
                LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
                BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.stdenv.cc.libc.dev}/include";
                LLVM_COV = "${(toolchainFor pkgs).coverageTools}/llvm-cov";
                LLVM_PROFDATA = "${(toolchainFor pkgs).coverageTools}/llvm-profdata";
                HYPRIDLE_TEST_BIN = lib.getExe' packages.bar-managedHypridle "hypridle";
                LOCATION_GEOCLUE_AGENT = "${packages.bar-locationGeoclue}/libexec/geoclue-2.0/demos/agent";
                RUST_BACKTRACE = "1";
              }
            );
          # The lens signs approvals with ssh-keygen, and so do its tests.
          lens = [ pkgs.openssh ];
        in
        ui.devShells
        // {
          default = shell {
            inherit pkgs;
            extraPackages = lens;
          };
          # For `tv test` and `tv gate`, which run the tests of every package.
          everything = shell {
            inherit pkgs;
            extraPackages = lens ++ ui.buildInputs;
            env = ui.testEnv;
          };
          # The audio stack that bt-daemon is packaged and deployed with.
          bt = shell {
            pkgs = audioPkgs;
            extraPackages = [
              audioPkgs.bluez
              audioPkgs.wireplumber
            ];
          };
          # Desktop programs for clip-daemon's live acceptance runs.
          clip = shell {
            inherit pkgs;
            extraPackages = with pkgs; [
              bubblewrap
              ghostty
              grim
              hyprland
              labwc
              quickshell
              packages.clip-imageEditor
              wayland-utils
              wl-clipboard
              wtype
            ];
          };
        };
    };
}
