{
  description = "she3list user interface: platform layer, kit and gallery";

  inputs = {
    # The same channel as the she3list workspace. flake.lock says which revision.
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    crane.url = "github:ipetkov/crane";
    # GPUI needs a newer Rust than nixpkgs has. This input moves the compiler.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      crane,
      rust-overlay,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      inherit (pkgs) lib;
      toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      craneLib = (crane.mkLib pkgs).overrideToolchain toolchain;

      # Linked at build time.
      buildInputs = [
        pkgs.fontconfig
        pkgs.freetype
        pkgs.libxkbcommon
        pkgs.wayland
      ];
      # Opened with dlopen at run time, so they must be on the rpath.
      runtimeLibs = [
        pkgs.libglvnd
        pkgs.libxkbcommon
        pkgs.vulkan-loader
        pkgs.wayland
      ];
      # Screenshots are drawn on the processor, so they are the same on every
      # machine and need no graphics card.
      softwareVulkan = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
      testEnv = {
        LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
        VK_DRIVER_FILES = softwareVulkan;
      };

      common = {
        pname = "she3list-ui";
        version = "0.1.0";
        strictDeps = true;
        nativeBuildInputs = [ pkgs.pkg-config ];
        inherit buildInputs;
        cargoExtraArgs = "--locked";
        CARGO_BUILD_JOBS = "6";
      };
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.lock
          ./Cargo.toml
          ./checks
          ./design
          ./ui
        ];
      };
      # The dependency layer: rebuilt only when Cargo.toml or Cargo.lock change.
      dummySrc = craneLib.mkDummySrc { inherit src; };
      release = craneLib.buildDepsOnly (
        common
        // {
          inherit dummySrc;
          pname = "she3list-ui-release";
          buildPhaseCargoCommand = "cargoWithProfile build --locked -p gallery";
          doCheck = false;
        }
      );
      # Tests turn on GPUI's test-support feature, which is another build of it.
      tested = craneLib.buildDepsOnly (
        common
        // {
          inherit dummySrc;
          pname = "she3list-ui-tested";
          CARGO_PROFILE = "dev";
          buildPhaseCargoCommand = ''
            cargo clippy --locked --workspace --all-targets
            cargo test --locked --workspace --all-targets --no-run
          '';
          doCheck = false;
        }
      );
      gallery = craneLib.buildPackage (
        common
        // {
          inherit src;
          pname = "she3list-gallery";
          cargoArtifacts = release;
          cargoExtraArgs = "--locked -p gallery";
          doCheck = false;
          postFixup = ''
            patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/gallery
          '';
          meta.mainProgram = "gallery";
        }
      );
    in
    {
      packages.${system} = {
        inherit gallery;
        default = gallery;
      };

      checks.${system} = {
        inherit gallery;
        format = craneLib.cargoFmt { inherit src; pname = "she3list-ui"; version = "0.1.0"; };
        clippy = craneLib.cargoClippy (
          common
          // {
            inherit src;
            cargoArtifacts = tested;
            CARGO_PROFILE = "dev";
            cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
          }
        );
        tests = craneLib.cargoTest (
          common
          // testEnv
          // {
            inherit src;
            cargoArtifacts = tested;
            CARGO_PROFILE = "dev";
            nativeCheckInputs = [ pkgs.dbus ];
            cargoTestExtraArgs = "--workspace";
          }
        );
      };

      devShells.${system} = {
        default = pkgs.mkShell (
          testEnv
          // {
            nativeBuildInputs = [
              toolchain
              pkgs.dbus
              pkgs.pkg-config
            ];
            inherit buildInputs;
            CARGO_BUILD_JOBS = "6";
          }
        );
        # Tools for ui/nested/run: an isolated headless Hyprland to test in.
        nested = pkgs.mkShell {
          packages = [
            pkgs.bubblewrap
            pkgs.dbus
            pkgs.foot
            pkgs.grim
            pkgs.jq
            pkgs.labwc
            pkgs.wl-clipboard
          ];
          LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
        };
      };

      formatter.${system} = pkgs.nixfmt-tree;
    };
}
