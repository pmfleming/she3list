{
  description = "she3list proof toolchain: Lean, Charon, Aeneas and Kani, pinned together";

  inputs = {
    # Aeneas fixes everything on the Lean route: its lock file names the Charon
    # commit, and its Lean library names the Lean release. Move them together.
    aeneas.url = "github:AeneasVerif/aeneas/f06cd91e15348b9f52dd41a932ba96f5c3cfbb95";
    nixpkgs.follows = "aeneas/nixpkgs";
    # For the Rust beta that Kani's release bundle was built with, and for the
    # stable Rust that builds `tv`.
    rust-overlay = {
      url = "github:oxalica/rust-overlay/dc0ed2f6afc305ab037ef68366c83e51af2ad3bf";
      inputs.nixpkgs.follows = "aeneas/nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      aeneas,
      rust-overlay,
    }:
    let
      system = "x86_64-linux";
      inherit (nixpkgs) lib;
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };

      lean = pkgs.callPackage ./nix/lean.nix {
        version = "4.38.0-rc2";
        hash = "sha256-uBL72sxhIh9zKmH0UeWmejNOJxpjQnLU/KL1N6Lk+Eo=";
      };

      kani = pkgs.callPackage ./nix/kani.nix {
        version = "0.69.0";
        bundleHash = "sha256-HhCF6nhMFTAnvAFgs3/FMO++utMXURWPKoBjaE3iPjU=";
        srcHash = "sha256-ka21AV/haIcDkWomgtqjoh8QY7i2qHYIaE+GzYRGZMA=";
        cargoHash = "sha256-Snu1OEUVg09R8NlTIae/l3rtZ4cqLbYRVTygnFCah1E=";
        kaniToolchain = pkgs.rust-bin.beta."2026-12-22".minimal.override {
          extensions = [
            "llvm-tools"
            "rustc-dev"
            "rust-src"
            "rustfmt"
          ];
        };
      };

      aeneasLean = pkgs.callPackage ./nix/aeneas-lean.nix {
        inherit lean;
        aeneasSrc = aeneas;
        # One hash per package in Aeneas's backends/lean/lake-manifest.json, which
        # fixes the commits.
        packageHashes = {
          mathlib = "sha256-Rz2nToAyvbkaw9HUjAY0Wk99CMpUy1C3qoL89PvoUPw=";
          plausible = "sha256-LmlKh0xmo0MYCymztlDgsbmcFqHzFz3r8OkWA3ow+fA=";
          LeanSearchClient = "sha256-S9EmACLJbLfxfb9fZGTWNHyn2TzCiC03G9Wv7srZxtU=";
          importGraph = "sha256-ZGe/YFAEvSZGHLFkRvYejslK9wwt43X9fV1IPOlkvAE=";
          proofwidgets = "sha256-zAHXUL6Wm65b2/e8m6fw67w3GNlNr32aSjmBYBtUSJY=";
          aesop = "sha256-WGpyADxGdQVMutcM7aq+Q8sUL0klPZSfedFux8Z2Lyo=";
          Qq = "sha256-jivQm7wrfdukXPoD2Xgs9XhV1z99vocTqyka1y4jDiQ=";
          batteries = "sha256-KC0k1Nfj5hdEoeGOSjQ0E6AT/SuXyJd8NoIT6Jh/esI=";
          Cli = "sha256-+WUoIrJx6wxrOLrskUYIstb9RFVoRCcN83mEceJsm98=";
        };
        mathlibCacheHash = "sha256-W7uosUUt9L+DsOrsqGTO/E4soM+CZqUgYxPh0UswDUE=";
      };
      aeneasPkgs = aeneas.packages.${system};

      # The version that the whole workspace is built with.
      rust =
        pkgs.rust-bin.stable.${(lib.importTOML ../../../rust-toolchain.toml).toolchain.channel}.minimal;
      tv = pkgs.callPackage ./nix/tv.nix {
        inherit rust;
        rustPlatform = pkgs.makeRustPlatform {
          cargo = rust;
          rustc = rust;
        };
      };

      scripts = pkgs.callPackage ./nix/scripts.nix {
        inherit lean kani tv;
        inherit (aeneasPkgs) aeneas charon;
        aeneas-lean = aeneasLean;
        workspace = pkgs.callPackage ./nix/workspace.nix { aeneas-lean = aeneasLean; };
        flakeLock = ./flake.lock;
        versions = {
          lean = "4.38.0-rc2";
          aeneas = aeneas.rev;
          charon = aeneas.inputs.charon.rev;
          mathlib = "v4.38.0-rc2";
          kani = "0.69.0";
        };
      };
    in
    {
      packages.${system} = {
        inherit lean kani tv;
        inherit (aeneasPkgs) aeneas charon;
        aeneas-lean = aeneasLean;
        inherit (scripts)
          lean-check
          kani-check
          selftest
          probe
          ;
      };

      # For writing proofs by hand; the checks do not use it.
      devShells.${system}.default = pkgs.mkShell {
        packages = [
          lean
          aeneasPkgs.aeneas
          aeneasPkgs.charon
          kani
        ];
        AENEAS_LEAN = "${aeneasLean}";
      };
    };
}
