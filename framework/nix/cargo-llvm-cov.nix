# Rust 1.101 builds into Cargo's second `build-dir` layout, in which older
# releases find no test programs. Drop this file for `pkgs.cargo-llvm-cov` once
# nixpkgs has 0.9.3 or later.
{ fetchFromGitHub, rustPlatform }:
rustPlatform.buildRustPackage rec {
  pname = "cargo-llvm-cov";
  version = "0.9.4";
  src = fetchFromGitHub {
    owner = "taiki-e";
    repo = pname;
    rev = "v${version}";
    hash = "sha256-8LczSHRZNG6Me/hIy85p9yT7iSV+dOqw4VcWQj049iI=";
  };
  cargoHash = "sha256-tzgHhnoIKtL4eF/M1pLnSHevFGeORF2PQ7n+WsPvkaY=";
  # Its tests need the LLVM tools of the compiler that nixpkgs builds with.
  doCheck = false;
  meta.mainProgram = pname;
}
