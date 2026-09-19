{
  description = "Systemd-scheduled privileged update worker";
  outputs = _: {
    # The host supplies its already-pinned package set and shared deployment
    # helpers. This package adds no competing framework/nixpkgs revision.
    lib.mkPackage = import ./package.nix;
  };
}
