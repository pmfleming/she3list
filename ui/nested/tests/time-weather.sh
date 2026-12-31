# The Time and weather panel in the shell, beside the others and with its made-up daemon.
# sized NAME WxH: waits until the window has that size.
sized() {
  for _ in $(seq 20); do [ "$(panel_size)" = "$2" ] && break; sleep 0.2; done
  same "$1" "$(panel_size)" "$2"
}
other_window
start_shell
send key super+F12
expect "its shortcut opens the panel" panel true
expect "which is Time and weather" which time-weather
expect "it takes the keyboard" grabbing true
expect "the list has the marker" at list
expect "with every city" rows 5
sized "it opens as a list" 453x656

# Keys: the time is moved from the list, typed as 21:30, dropped, moved and kept.
send key alt+t
expect "Alt T from the list moves the time" at edit
sized "for which the page unfolds" 1040x656
send type 2130
expect "digits belong to the time, not to the search" rows 5
send key Escape
expect "Escape gives now back" at field
send key Escape
expect "and then the list" at list
send key alt+t; send type 2130; send key Return
expect "Enter keeps the time" at field
send key alt+n
expect "Alt N gives now back" at field
send key Escape
send key F7
expect "F7 opens the weather, the list keeps the keys" at list
send key Down; send key F7
expect "and closes it" at list

# The pointer: on the picture, on a row, on the tabs.
sleep 1
send click 700 500
expect "a press on the picture puts the marker there" at field
send drag 700 500 800 500
expect "and so does a pull that is let go" at field
send key Escape; send key Escape
expect "Escape goes back to the list" at list
send click 240 183
expect "a press on a row stays in the list" at list
send click 858 636
send drag 700 400 800 400
expect "the picture of the weather takes the hand too" at field
send key Escape; send key Escape
expect "and lets it go" at list

# The search for places: the saved ones at once, the others when the daemon has them.
send type to
expect "typing searches, here and in the world" rows 3
send key Escape
expect "Escape shows the saved ones again" rows 5
send type toronto
expect "a city that is not saved is found" rows 1
send key Down; send key alt+a
expect "Alt A saves it" at list
sleep 1.5
send key Up; send key Escape
expect "it stays when the search is cleared" rows 6

# The settings.
send click 403 47
expect "the gear opens the settings" at field
send key Escape
expect "and Escape goes back to where it was" at search

# There is one panel at a time.
send click 34 696
expect "another button opens the sample" which sample
send click 96 696
expect "another one Media" which media
send click 158 696
expect "and its own this one" which time-weather
expect "with the keyboard" grabbing true
expect "and what was saved" rows 6
sized "as a list again" 453x656
send type b
expect "that hears keys" at search
send key Escape; send key Escape
expect "Escape in the empty search closes it" panel false
"$SHE3LIST" open time-weather > /dev/null
expect "it can be asked for by name" which time-weather
send click 1150 300
expect "a press outside closes it" closed Outside
send type b; send key Return
same "the other window got no other key" "$(cat "$typed")" b
