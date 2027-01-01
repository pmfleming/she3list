# The gallery program shows a scene without disturbing what is under it, and can
# be used when it has the permit.
gallery=${STAND%/examples/stand}/gallery
layers() { hyprctl layers -j | jq -r '[.[].levels[][] | select(.namespace == "she3list-gallery") | "\(.w)x\(.h)"] | join(" ")'; }
if [ -x "$gallery" ]; then
  other_window
  (unset SHE3LIST_KEYBOARD; exec "$gallery" players) >&2 & shown=$!
  sleep 2.5
  same "a scene is shown" "$(layers)" 453x500
  send type through; send click 640 360; send key Return
  same "keys and presses go through it" "$(cat "$typed")" through
  kill $shown; wait $shown 2> /dev/null
  "$gallery" frame-folded >&2 & shown=$!
  sleep 2.5
  same "with the permit too, made to fit" "$(layers)" 453x720
  send key Escape; sleep 0.5
  same "Escape closes it" "$(layers)" ""
  wait $shown; same "and ends the program" $? 0
fi
