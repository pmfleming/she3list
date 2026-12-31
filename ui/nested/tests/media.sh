# The Media panel in the shell, beside the sample and with its made-up daemon.
# sized NAME WxH: waits until the window has that size.
sized() {
  for _ in $(seq 20); do [ "$(panel_size)" = "$2" ] && break; sleep 0.2; done
  same "$1" "$(panel_size)" "$2"
}
other_window
start_shell
send key super+F11
expect "its shortcut opens the panel" panel true
expect "which is Media" which media
expect "it takes the keyboard" grabbing true
expect "the list has the marker" at list
expect "with every player" rows 3
sized "it opens as a list" 453x656

# Keys: a place is chosen from the list, typed as 2:00, dropped, chosen and sent.
send key alt+t
expect "Alt T from the list chooses a place" at edit
sized "for which the page unfolds" 1040x656
send type 200
expect "digits belong to the place, not to the search" rows 3
send key Escape
expect "Escape drops it" at list
sized "and folds the page that was opened for it" 453x656
send key Right
sized "Right opens the page" 1040x656
send key alt+t; send type 200; send key Return
expect "Enter goes there and back to the list" at list

# The pointer: on the line, on a row, on a button.
sleep 1
send click 820 548
expect "a press on the line chooses a place" at edit
send drag 820 548 900 548
expect "a pull moves it" at edit
send key Escape
expect "Escape drops it, and the marker stays where the hand was" at field
send click 240 213
expect "a press on a row stays in the list" at list
send type ferry
expect "typing searches" rows 1
send key Escape
expect "Escape shows all again" rows 3

# The settings of the panel change what the list has.
send click 403 47
expect "the gear opens the settings" at field
send click 985 254
expect "the switch hides short sounds" rows 2
send type lantern
expect "a search in the settings goes to the list" at search
send key Escape
send key alt+Return
expect "the settings open again" at field
send click 985 254
expect "and shows them" rows 3
send key Escape

# There is one panel at a time.
send click 34 696
expect "the other button opens the sample" which sample
expect "in place of Media" grabbing true
expect "with its own rows" rows 7
send click 96 696
expect "and back" which media
expect "with the keyboard" grabbing true
sized "as a list again" 453x656
send type c
expect "that hears keys" at search
send key Escape; send key Escape
expect "Escape in the empty search closes it" panel false
"$SHE3LIST" open media > /dev/null
expect "it can be asked for by name" which media
"$SHE3LIST" toggle sample > /dev/null
expect "and so can the other" which sample
send click 1150 300
expect "a press outside closes it" closed Outside
send type b; send key Return
same "the other window got no other key" "$(cat "$typed")" b
