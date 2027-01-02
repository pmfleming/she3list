#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: connect-parity-probe.sh --execute [options]

Compare nm-daemon and nmcli connection behavior for visible Wi-Fi networks.

This is intentionally disruptive: it may connect to and disconnect from many
visible networks. Without --execute it only writes which ones it would try.

Options:
  --execute                 actually attempt connections
  --log-dir DIR             write logs under DIR (default: $XDG_STATE_HOME/nm-daemon/connect-parity/<timestamp>)
  --nm-daemon-bin PATH      nm-daemon binary (default: nm-daemon)
  --nmcli-bin PATH          nmcli binary (default: nmcli)
  --timeout SECONDS         per-attempt timeout (default: 90)
  --cooldown SECONDS        pause after disconnect/failure (default: 2)
  --limit N                 test at most N visible networks
  --order ORDER             nm-daemon-first, nmcli-first, alternate (default: nm-daemon-first)
  --skip-needs-secret       skip secured networks without a saved profile of their name
  --no-restore              do not try to restore the initially active profile at the end
  -h, --help                show this help

Outputs, with a tab between two columns:
  networks.tsv              the networks, one for each name and security
  attempts.tsv              one line for each attempt
  summary.txt               counts, and where the two differ
  stdout/<id>-<engine>.out  raw command stdout per attempt
  stderr/<id>-<engine>.err  raw command stderr per attempt
EOF
}

execute=false
log_dir=
nm_daemon_bin=${NM_DAEMON_BIN:-nm-daemon}
nmcli_bin=${NMCLI_BIN:-nmcli}
attempt_timeout=90
cooldown=2
limit=0
order=nm-daemon-first
skip_needs_secret=false
restore_initial=true

while [ "$#" -gt 0 ]; do
  case "$1" in
    --execute) execute=true ;;
    --log-dir) log_dir=${2:?--log-dir requires a value}; shift ;;
    --nm-daemon-bin) nm_daemon_bin=${2:?--nm-daemon-bin requires a value}; shift ;;
    --nmcli-bin) nmcli_bin=${2:?--nmcli-bin requires a value}; shift ;;
    --timeout) attempt_timeout=${2:?--timeout requires a value}; shift ;;
    --cooldown) cooldown=${2:?--cooldown requires a value}; shift ;;
    --limit) limit=${2:?--limit requires a value}; shift ;;
    --order) order=${2:?--order requires a value}; shift ;;
    --skip-needs-secret) skip_needs_secret=true ;;
    --no-restore) restore_initial=false ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage; exit 2 ;;
  esac
  shift
done

case "$order" in
  nm-daemon-first|nmcli-first|alternate) ;;
  *) echo "invalid --order: $order" >&2; exit 2 ;;
esac

progress() {
  printf '[%s] %s\n' "$(date -u +%H:%M:%S)" "$*" >&2
}

for command in awk date timeout "$nm_daemon_bin" "$nmcli_bin"; do
  if ! command -v "$command" >/dev/null 2>&1; then
    echo "missing required command: $command" >&2
    exit 2
  fi
done

now_ms() { date +%s%3N; }

if [ -z "$log_dir" ]; then
  state_home=${XDG_STATE_HOME:-$HOME/.local/state}
  log_dir="$state_home/nm-daemon/connect-parity/$(date -u +%Y%m%dT%H%M%SZ)"
fi
mkdir -p "$log_dir/stdout" "$log_dir/stderr"
progress "Writing probe logs to $log_dir"

initial_profile=$("$nmcli_bin" -t -f UUID,TYPE connection show --active \
  | awk -F: '$2 == "802-11-wireless" { print $1; exit }')
saved=$("$nmcli_bin" --escape no -g NAME connection show)

ssids=() bssids=() ifnames=()
declare -A seen=()
networks_file="$log_dir/networks.tsv"
printf 'id\tssid\tbssid\tinterface\tsignal\tsecurity\n' > "$networks_file"
# One field on each line, so a colon in a name harms nothing. The strongest comes first.
while IFS= read -r ssid && IFS= read -r bssid && IFS= read -r ifname \
  && IFS= read -r signal && IFS= read -r security; do
  ssid=${ssid#SSID:} bssid=${bssid#BSSID:} ifname=${ifname#DEVICE:}
  signal=${signal#SIGNAL:} security=${security#SECURITY:}
  if [ -z "$ssid" ] || [ -n "${seen["$ssid/$security"]:-}" ]; then continue; fi
  if [ "$skip_needs_secret" = true ] && [ -n "$security" ] \
    && ! grep -Fxq -- "$ssid" <<< "$saved"; then
    continue
  fi
  if [ "$limit" -gt 0 ] && [ "${#ssids[@]}" -ge "$limit" ]; then break; fi
  seen["$ssid/$security"]=1
  printf '%04d\t%s\t%s\t%s\t%s\t%s\n' \
    "${#ssids[@]}" "${ssid//$'\t'/ }" "$bssid" "$ifname" "$signal" "$security" >> "$networks_file"
  ssids+=("$ssid") bssids+=("$bssid") ifnames+=("$ifname")
done < <("$nmcli_bin" --escape no -t -m multiline -f SSID,BSSID,DEVICE,SIGNAL,SECURITY device wifi list)
progress "Selected ${#ssids[@]} network(s)"

if [ "$execute" != true ]; then
  echo "Dry run complete. Review $networks_file"
  echo "Re-run with --execute to attempt connections."
  exit 0
fi

attempts_file="$log_dir/attempts.tsv"
printf 'id\tengine\texit\tmilliseconds\n' > "$attempts_file"

attempt() {
  local id=$1 engine=$2 ssid=$3 bssid=$4 ifname=$5 start status=0
  local command
  case "$engine" in
    nm-daemon)
      command=("$nm_daemon_bin" wifi connect "$ssid" --bssid "$bssid" --ifname "$ifname") ;;
    nmcli)
      command=("$nmcli_bin" --wait "$attempt_timeout" device wifi connect "$ssid"
        bssid "$bssid" ifname "$ifname") ;;
  esac
  start=$(now_ms)
  timeout "${attempt_timeout}s" "${command[@]}" \
    > "$log_dir/stdout/$id-$engine.out" 2> "$log_dir/stderr/$id-$engine.err" < /dev/null \
    || status=$?
  printf '%s\t%s\t%s\t%s\n' "$id" "$engine" "$status" $(($(now_ms) - start)) >> "$attempts_file"
  progress "[$id] $engine: exit=$status"
  if [ "$status" -eq 0 ]; then
    "$nm_daemon_bin" wifi disconnect > "$log_dir/stdout/$id-$engine-disconnect.out" \
      2> "$log_dir/stderr/$id-$engine-disconnect.err" \
      || progress "[$id] $engine: the disconnect failed"
  fi
  sleep "$cooldown"
}

for index in "${!ssids[@]}"; do
  id=$(printf '%04d' "$index")
  progress "[$id] Network $((index + 1))/${#ssids[@]}: ${ssids[$index]}"
  engines=(nm-daemon nmcli)
  if [ "$order" = nmcli-first ] || { [ "$order" = alternate ] && [ $((index % 2)) -eq 1 ]; }; then
    engines=(nmcli nm-daemon)
  fi
  for engine in "${engines[@]}"; do
    attempt "$id" "$engine" "${ssids[$index]}" "${bssids[$index]}" "${ifnames[$index]}"
  done
done

if [ "$restore_initial" = true ] && [ -n "$initial_profile" ]; then
  progress "Restoring the initially active profile"
  "$nmcli_bin" --wait "$attempt_timeout" connection up uuid "$initial_profile" \
    > "$log_dir/stdout/restore.out" 2> "$log_dir/stderr/restore.err" < /dev/null \
    || progress "The initially active profile does not come back"
fi

awk -F'\t' '
  NR > 1 {
    tried[$2]++; time[$2] += $4; ids[$1] = 1
    if ($3 == 0) { worked[$2]++; well[$1, $2] = 1 }
  }
  END {
    for (engine in tried)
      printf "%s: %d attempts, %d connected, %d ms on average\n",
        engine, tried[engine], worked[engine], time[engine] / tried[engine]
    for (id in ids) {
      if (!well[id, "nm-daemon"] && well[id, "nmcli"]) print id ": only nmcli connected"
      if (well[id, "nm-daemon"] && !well[id, "nmcli"]) print id ": only nm-daemon connected"
    }
  }
' "$attempts_file" | sort > "$log_dir/summary.txt"

cat "$log_dir/summary.txt"
echo "Attempts: $attempts_file"
