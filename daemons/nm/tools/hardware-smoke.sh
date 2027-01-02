#!/usr/bin/env bash
# Read-only NetworkManager smoke checks of the freshly built direct CLI.
# Never starts/stops a daemon, requests a scan, or mutates a network/profile.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
export LC_ALL=C
binary="${NM_DAEMON_BINARY:-$PWD/../../target/debug/nm-daemon}"
[[ -x "$binary" ]] || { echo 'Build first: cargo build --locked -p nm-daemon' >&2; exit 1; }
for tool in nmcli timeout; do command -v "$tool" >/dev/null; done
mkdir -p target
out=$(mktemp -d "$PWD/target/hardware-smoke.XXXXXX")
mkdir "$out/runtime" "$out/state"
export XDG_RUNTIME_DIR="$out/runtime" XDG_STATE_HOME="$out/state"
devices() { nmcli -t -f DEVICE,TYPE,STATE,CON-PATH device status; }
devices > "$out/devices-before.txt"
# No SSIDs, BSSIDs, or UUIDs are printed in the public summary. Raw local
# evidence may identify networks and is retained only in this private directory.
probes=0
probe() {
  local name="$1-$2"
  if ! timeout 30s "$binary" --direct --log-file "$out/$name.log" "$@" \
    > "$out/$name.txt" 2> "$out/$name.stderr" || [[ ! -s "$out/$name.txt" ]]; then
    printf '%s failed; inspect private evidence in %s\n' "$name" "$out" >&2
    return 1
  fi
  probes=$((probes + 1))
}
probe wifi status
probe wifi networks
probe wifi saved
probe network status
probe network connectivity
probe network inventory
probe hotspot capabilities
probe hotspot status
probe vpn list
probe vpn status
devices > "$out/devices-after.txt"
cmp -s "$out/devices-before.txt" "$out/devices-after.txt" || {
  printf 'device state changed during read-only checks; inspect %s before claiming pass\n' "$out" >&2
  exit 1
}
grep -q '^Network: ' "$out/wifi-status.txt" || { echo 'requires an active Wi-Fi test host' >&2; exit 1; }
{
  printf 'read-only probes passed: %s\n' "$probes"
  grep '^Signal: ' "$out/wifi-status.txt"
  head -n 1 "$out/hotspot-capabilities.txt"
  printf 'device states unchanged\n'
  printf 'disruptive lifecycle tests: not run, they need a recovery link and explicit test profiles\n'
} | tee "$out/summary.txt"
printf 'Private evidence: %s\n' "$out"
