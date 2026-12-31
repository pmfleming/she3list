# Global shortcuts, their names, and what happens when they are taken.
start
expect "offered" shortcuts offered
hyprctl eval 'hl.bind("SUPER + F8", hl.dsp.global("she3list-stand:panel"))' > /dev/null
send key super+F8
expect "a bind added while running works" pressed 1
hyprctl eval 'hl.unbind("SUPER + F8")' > /dev/null
send key super+F8; sleep 0.4
expect "and stops working when removed" pressed 1
send key super+F9
expect "the configured one works" pressed 2
# A second copy, with its own folder for its socket and the same display.
mkdir "$XDG_RUNTIME_DIR/second"
ln -s "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" "$XDG_RUNTIME_DIR/hypr" "$XDG_RUNTIME_DIR/second"
second() { XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR/second "$STAND" "$@"; }
second run >&2 & sleep 3
expect "the first still has it" shortcuts offered
send key super+F9
expect "a press reaches the first" pressed 3
# The protocol promises an error for the second. Hyprland 0.57 does not send it.
same "canary: and the second copy as well" "$(second status | sed -n 's/^pressed: //p')" 1
second quit > /dev/null
expect "the bus is followed without tokio" bus true
