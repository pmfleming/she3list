# The shell without SHE3LIST_KEYBOARD=take is only looked at.
unset SHE3LIST_KEYBOARD
other_window
start_shell
expect "no permit" permit false
"$SHE3LIST" open > /dev/null
expect "the panel is shown" panel true
sleep 0.8
expect "without grabbing" grabbing false
send type a; send click 200 300; send type b
send click 40 696; send type c; send key Escape
expect "presses on the bar go through it" panel true
expect "and no key reached the engine" rows 7
"$SHE3LIST" close > /dev/null
expect "it can be closed by asking" panel false
send key Return
case "$(cat "$typed")" in abc*) passed "every key reached the window" ;; *) failed "the window got '$(cat "$typed")'" ;; esac
# Monitors come and go.
hyprctl -q output create headless T2
expect "a new monitor gets a bar" bars "T2 WAYLAND-1"
hyprctl -q output remove T2
expect "and loses it" bars "WAYLAND-1"
