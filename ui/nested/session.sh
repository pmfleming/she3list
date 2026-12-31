# Started by ui/nested/run inside the sandbox: labwc, then Hyprland, then the
# script given as argument. What scripts use is described at each function.
here=$(dirname "$(readlink -f "$0")")
script=$1

wait_for_socket() {
  for _ in $(seq 150); do
    for s in "$XDG_RUNTIME_DIR"/wayland-?; do
      if [ -S "$s" ] && [ "${s##*/}" != "$1" ]; then echo "${s##*/}"; return; fi
    done
    sleep 0.1
  done
  echo "no compositor socket" >&2; exit 1
}

WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 labwc -C "$here/labwc" >&2 &
parent=$(wait_for_socket none) || exit 1
WAYLAND_DISPLAY=$parent "$HYPRLAND" --config "$here/hyprland.lua" > /dev/null 2>&1 &
WAYLAND_DISPLAY=$(wait_for_socket "$parent") || exit 1
export WAYLAND_DISPLAY
sleep 1
HYPRLAND_INSTANCE_SIGNATURE=$(ls "$XDG_RUNTIME_DIR/hypr" | head -n 1)
export HYPRLAND_INSTANCE_SIGNATURE

mkfifo "$XDG_RUNTIME_DIR/input"
# A script that plugs the pointer in itself says so in its text.
grep -q "^send pointer" "$script" && export NEST_LATE_POINTER=1
"$DRIVER" < "$XDG_RUNTIME_DIR/input" >&2 &
exec 7> "$XDG_RUNTIME_DIR/input"

failures=0
# send COMMAND...: one line for examples/nested_input.rs
send() { echo "$*" >&7; sleep 0.3; }
state() { "$STAND" status 2> /dev/null | sed -n "s/^$1: //p"; }
passed() { echo "ok    $1"; }
failed() { echo "FAIL  $1"; failures=$((failures + 1)); }
# expect NAME FIELD VALUE: waits up to 4 s for a field of `stand status`.
expect() {
  local actual
  for _ in $(seq 20); do
    actual=$(state "$2")
    if [ "$actual" = "$3" ]; then passed "$1"; return; fi
    sleep 0.2
  done
  failed "$1: $2 is '$actual', expected '$3'"
}
# same NAME ACTUAL EXPECTED: compares two texts.
same() { if [ "$2" = "$3" ]; then passed "$1"; else failed "$1: got '$2', expected '$3'"; fi; }
# start [ARGS]: runs the stand and waits until it answers.
start() {
  "$STAND" run "$@" >&2 & stand=$!
  for _ in $(seq 100); do
    # Hyprland lists a window once it has been drawn.
    if [ -n "$(state bars)" ] && hyprctl layers | grep -q she3list-stand-bar; then sleep 0.3; return; fi
    sleep 0.1
  done
  echo "the stand did not start" >&2; exit 1
}
# start_shell: runs the shell itself and waits until it answers. From then on
# `state` and `expect` ask it instead of the stand.
start_shell() {
  state() { "$SHE3LIST" status 2> /dev/null | sed -n "s/^$1: //p"; }
  "$SHE3LIST" >&2 & shell=$!
  for _ in $(seq 100); do
    if [ -n "$(state bars)" ] && hyprctl layers | grep -q she3list-bar; then sleep 0.3; return; fi
    sleep 0.1
  done
  echo "the shell did not start" >&2; exit 1
}
# How big the shell's panel is on the screen, such as 1040x656, or nothing.
panel_size() {
  hyprctl layers -j | jq -r '[.[].levels[][] | select(.namespace == "she3list-panel") | "\(.w)x\(.h)"] | join(" ")'
}
# A window that writes what is typed into it to $typed after Return.
typed=$XDG_RUNTIME_DIR/typed
other_window() { foot sh -c "cat > $typed" >&2 & sleep 1.5; }
. "$script"

"$STAND" quit > /dev/null 2>&1
"$SHE3LIST" quit > /dev/null 2>&1
[ $failures = 0 ]
