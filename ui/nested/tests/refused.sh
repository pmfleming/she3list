# Without SHE3LIST_KEYBOARD=take, as on a desktop somebody works on, neither the
# keyboard nor the pointer is taken from the window under the panel.
unset SHE3LIST_KEYBOARD
other_window
start
expect "no permit" permit false
send type a
"$STAND" open > /dev/null
expect "the panel is shown" panel true
sleep 0.8
expect "without grabbing" grabbing false
send type b; send click 200 640; send type c
send click 40 696; send type d
expect "a press on the bar goes through it" bar-presses 0
expect "nothing was typed into the panel" text '"" selected "" composing None'
"$STAND" layer bottom > /dev/null; sleep 0.5; send type e
"$STAND" size 300 200 > /dev/null; sleep 0.5; send type f
"$STAND" close > /dev/null; send key Return
same "every key reached the window" "$(cat "$typed")" abcdef
"$DRIVER" < /dev/null >&2 && passed "the driver runs in the sandbox" || failed "the driver"
(unset SHE3LIST_NESTED; "$DRIVER" < /dev/null >&2) && failed "the driver ran unmarked" || passed "the driver refuses without the variable"
mv "$XDG_RUNTIME_DIR/she3list-nested" "$XDG_RUNTIME_DIR/away"
"$DRIVER" < /dev/null >&2 && failed "the driver ran without the marker" || passed "the driver refuses without the marker"
