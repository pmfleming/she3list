# Dependency upgrade — 2026-11-27

## Runtime (Nix)

- `runtimeNixpkgs` (`nixos-unstable`, `2786a2a`): **PipeWire 1.6.11**, WirePlumber
  0.5.19, BlueZ 5.87. PipeWire 1.6.9/1.6.10 lose the HFP microphone after the first
  headset session; the module and flake check now require `>= 1.6.11`.
- `nixpkgs` (`nixos-26.05`, `0dc498b`): still Rust/Cargo/Clippy/rustfmt 1.95.0, so
  the framework toolchain policy is unchanged. The stable channel still ships BlueZ
  5.86 / PipeWire 1.6.6, so the runtime overlay remains necessary.

## Rust crates

- `rust-version` 1.88 → 1.95, matching the only supported toolchain. This also lets
  the MSRV-aware resolver select current releases (e.g. `uuid` 1.29).
- RustCrypto generation: `aes` 0.8 → 0.9 (`cipher` 0.5), `sha2` 0.10 → 0.11,
  `p256` 0.13 → 0.14. `ToEncodedPoint` → `ToSec1Point`; ephemeral ECDH keys use
  `Generate::generate_from_rng`.
- `rand` 0.8 → 0.10. Key material and nonces still come directly from the OS RNG
  (`UnwrapErr(SysRng)`, panicking on failure exactly like the former `OsRng`).
- `zbus` 5.19, `zvariant` 5.15, `tokio` 1.54 and all compatible transitive updates.
  `tokio` 1.54 resolves RUSTSEC-2026-0386 and removes the yanked `async-executor`.
- `AsyncFd::new` is deprecated as I/O-unsafe; the HCI management socket now goes
  through one `register` helper whose `OwnedFd` input satisfies its safety contract.

Deferred: `zbus` 6 — `shelllist-daemon-tokio` exposes `zbus::Connection` in its
public API, so it must migrate in the framework together with every consumer.

## Validation

- `just check`: fmt, strict Clippy, 86 Rust + 2 Python tests, `cargo audit`,
  coverage **60.03%** lines (gate 50%). Existing AES/SHA-256/HMAC vectors pass.
- `cargo audit`: no vulnerabilities; the three known unmaintained warnings for
  `zbus_names`, `zvariant`, `zvariant_derive` remain (zbus 6 migration).
- `local-build check . --max-jobs 2 --cores 4`: passed; runtime check reports
  BlueZ 5.87, PipeWire 1.6.11, WirePlumber 0.5.19.

**Not done:** no host switch. HFP microphone behaviour across repeated headset
sessions must be accepted on hardware after deploying the audio-stack module.

## Follow-up — 2026-12-16

The `nixpkgs` build pin is back on the Shelllist product pin (`nixos-26.05`,
`8eeec93`), because the product build-input policy requires every product repository
to share one `nixpkgs` pin. `runtimeNixpkgs` (`2786a2a`) is unchanged and still
supplies PipeWire 1.6.11, WirePlumber 0.5.19 and BlueZ 5.87.
