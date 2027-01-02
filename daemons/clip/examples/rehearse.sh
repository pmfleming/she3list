#!/usr/bin/env bash
# Runs the acceptance rehearsal cut off from the session of whoever starts it: no display, no
# host D-Bus, no network, its own process space, its own runtime folder and its own /tmp. The
# home is empty there, and nothing outside can be written.
#
#   nix develop .#clip -c daemons/clip/examples/rehearse.sh [ARGUMENTS OF THE EXAMPLE]
#
# `just rehearse` builds the programs first. `--package OUT` takes the daemon of a package.
#
# labwc is the parent of the nested Hyprland, which cannot start headless without a card.
# Everything started here ends with the sandbox.
set -u
script=$(readlink -f "$0")
root=$(readlink -f "$(dirname "$script")/../../..")
built=${CARGO_TARGET_DIR:-$root/target}/debug

inside() {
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
trap 'rm -rf "$run"' EXIT
mkdir "$run/labwc" && echo '<labwc_config/>' > "$run/labwc/rc.xml"
runtime=/run/user/$(id -u)
timeout "${NEST_TIMEOUT:-300}" bwrap --ro-bind / / --dev /dev --proc /proc \
  --dev-bind-try /dev/dri/renderD128 /dev/dri/renderD128 \
  --tmpfs "$HOME" --tmpfs /tmp --ro-bind "$root" "$root" --ro-bind "$built" "$built" \
  --tmpfs /run/user --bind "$run" "$runtime" --tmpfs /run/systemd --tmpfs /run/dbus \
  --unshare-net --unshare-pid --die-with-parent \
  --clearenv --setenv PATH "$PATH" --setenv HOME "$runtime" --setenv TMPDIR /tmp \
  --setenv XDG_RUNTIME_DIR "$runtime" --setenv CARGO_TARGET_DIR "$(dirname "$built")" \
  bash "$script" --inside "$@"
