#!/usr/bin/env bash
# Runs the acceptance rehearsal cut off from the session of whoever starts it: no display, no
# host D-Bus, no network, its own process space, its own runtime folder and its own /tmp. The
# home and /run are empty there, and no file outside can be written. A read-only folder does
# not keep anybody from a socket in it, so it begins only if none from outside is in reach,
# also none that nobody listens on at the moment.
#
#   nix develop .#clip -c daemons/clip/examples/rehearse.sh [ARGUMENTS OF THE EXAMPLE]
#
# `just rehearse` builds the programs first. `--package OUT` takes the daemon of a package.
#
# labwc is the parent of the nested Hyprland, which cannot start headless without a card.
# Everything started here ends with the sandbox, and the sandbox with this script.
set -u
script=$(readlink -f "$0")
root=$(readlink -f "$(dirname "$script")/../../..")
built=${CARGO_TARGET_DIR:-$root/target}/debug

inside() {
  # By looking, and by name for those in a folder that may be passed and not read. The store
  # takes no sockets.
  {
    find / \( -path /nix/store -o -path /proc -o -path /sys -o -path "$XDG_RUNTIME_DIR" \) \
      -prune -o -type s -print0 2> /dev/null
    tr '\n' '\0' < "$XDG_RUNTIME_DIR/outside"
  } > "$XDG_RUNTIME_DIR/sockets"
  while IFS= read -r -d '' socket; do
    [ ! -S "$socket" ] || { echo "A socket outside is in reach: $socket" >&2; return 1; }
  done < "$XDG_RUNTIME_DIR/sockets"
  WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 labwc -C "$XDG_RUNTIME_DIR/labwc" \
    > "$XDG_RUNTIME_DIR/labwc.log" 2>&1 &
  export WAYLAND_DISPLAY=wayland-0
  for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && break; sleep 0.1; done
  "$built/examples/turso_acceptance" --nested --binary "$built/clip-daemon" \
    --offer "$built/examples/acceptance-offer" "$@"
  code=$?
  [ $code = 0 ] || { echo "--- labwc"; tail -n 40 "$XDG_RUNTIME_DIR/labwc.log"; } >&2
  return $code
}

if [ "${1-}" = --inside ]; then shift; inside "$@"; exit; fi

run=$(mktemp -d "${TMPDIR:-/tmp}/clip-nest.XXXXXX") || exit
# What ran in the sandbox may take a moment to go.
trap 'rm -rf "$run" 2> /dev/null || { sleep 0.5; rm -rf "$run"; }' EXIT
# Every socket that somebody has with a path, which comes after seven fields and may have
# blanks. One that is relative says not where, and is found by looking.
sed -nE 's|^([^ ]+ +){7}(/.*)$|\2|p' /proc/net/unix | sort -u > "$run/outside"
mkdir "$run/labwc" && echo '<labwc_config/>' > "$run/labwc/rc.xml"
runtime=/run/user/$(id -u)
sandbox=
ends() {
  trap '' HUP INT TERM
  [ -z "$sandbox" ] || { kill "$sandbox"; wait "$sandbox"; }
  exit "$1"
}
trap 'ends 129' HUP
trap 'ends 130' INT
trap 'ends 143' TERM
hidden=()
for nix in /nix/var/nix/daemon-socket /nix/var/nix/gc-socket; do
  [ ! -d $nix ] || hidden+=(--tmpfs $nix)
done
timeout --foreground "${NEST_TIMEOUT:-300}" bwrap --ro-bind / / --dev /dev --proc /proc \
  --dev-bind-try /dev/dri/renderD128 /dev/dri/renderD128 \
  --tmpfs "$HOME" --tmpfs /tmp --ro-bind "$root" "$root" --ro-bind "$built" "$built" \
  --tmpfs /run --bind "$run" "$runtime" "${hidden[@]}" \
  --ro-bind-try /run/current-system /run/current-system \
  --ro-bind-try /run/opengl-driver /run/opengl-driver \
  --unshare-net --unshare-pid --die-with-parent \
  --clearenv --setenv PATH "$PATH" --setenv HOME "$runtime" --setenv TMPDIR /tmp \
  --setenv XDG_RUNTIME_DIR "$runtime" --setenv CARGO_TARGET_DIR "$(dirname "$built")" \
  bash "$script" --inside "$@" &
sandbox=$!
wait "$sandbox"
