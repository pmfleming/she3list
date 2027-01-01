#!/usr/bin/env bash
# Asks BlueZ and PipeWire as the daemon does, and changes nothing.
set -euo pipefail

bt_daemon=${1:-bt-daemon}

bluez=$("$bt_daemon" probe-bluez)
grep -q '^Radio: ' <<<"$bluez"
grep -qE '^(Adapter |No adapter$)' <<<"$bluez"
audio=$("$bt_daemon" probe-audio)
[[ -n $audio ]]
if grep -qiE '([0-9a-f]{2}:){5}[0-9a-f]{2}' <<<"$bluez$audio"; then
  echo 'an address was printed' >&2
  exit 1
fi
printf '%s\n\n%s\n' "$bluez" "$audio"
