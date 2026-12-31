# Bars follow monitors that come and go.
start
expect "one bar" bars "WAYLAND-1"
hyprctl -q output create headless T2
expect "a new monitor gets a bar" bars "T2 WAYLAND-1"
send layout 2560 720
send click 1320 300
send click 1320 696
expect "its bar opens the panel" panel true
"$STAND" close > /dev/null
hyprctl -q dispatch 'hl.dsp.focus({ monitor = "T2" })' > /dev/null
expect "Hyprland's focus is followed" monitor "T2 1280x720"
"$STAND" open > /dev/null
expect "a panel opens there" last Ready
hyprctl -q output remove T2
expect "unplugging closes its bar" bars "WAYLAND-1"
expect "and the panel on it" panel false
expect "which says so" last "Closed(Lost)"
for i in 1 2 3; do
  hyprctl -q output create headless "R$i"; sleep 0.4; hyprctl -q output remove "R$i"; sleep 0.4
done
expect "repeated plugging leaves no stray bars" bars "WAYLAND-1"
hyprctl -q output create headless T3; sleep 0.7; hyprctl -q output remove WAYLAND-1
expect "the first monitor can go away" bars "T3"
hyprctl -q output remove T3; sleep 0.7; hyprctl -q output create headless T4
expect "having no monitor at all is survived" bars "T4"
bars_mapped=$(hyprctl layers | grep -c she3list-stand-bar)
same "Hyprland sees exactly one bar" "$bars_mapped" 1
