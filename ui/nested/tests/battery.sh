# The Battery panel in the shell, on a screen that is 720 high, with its made-up daemon.
# sized NAME WxH: waits until the window has that size.
sized() {
  for _ in $(seq 20); do [ "$(panel_size)" = "$2" ] && break; sleep 0.2; done
  same "$1" "$(panel_size)" "$2"
}
other_window
start_shell
send key super+F8
expect "its shortcut opens the panel" panel true
expect "which is Battery" which battery
expect "it takes the keyboard" grabbing true
expect "the list has the marker" at list
expect "with the battery, the modes and the ways to sleep" rows 7
sized "it opens as a list" 453x656

# Keys: a limit is typed, dropped, refused and saved.
send key F7
sized "F7 unfolds the page of the levels" 1040x656
expect "the list keeps the keys" at list
send key alt+v
expect "Alt V opens a number" at edit
send type 25
expect "digits belong to it, not to the search" rows 7
send key Escape
expect "Escape leaves the number as it was" at field
send key alt+v; send type 25; send key Return
sleep 0.5
expect "a limit under the other one stays in the hand" at edit
send key BackSpace; send key BackSpace; send type 90; send key Return
expect "and Enter saves one that can be" at field
send key Escape
expect "Escape goes back to the list" at list

# The pointer: a line of the battery is pulled, its number is pressed, a mode is chosen.
sleep 1.5
send drag 632 475 632 435
expect "a line of the battery can be pulled" at field
sleep 1
send click 845 321
expect "a press on its number opens it for typing" at edit
send type 15; send key Return
expect "and Enter saves it" at field
sleep 1
send click 831 362
expect "what happens there is chosen" at field
sleep 1
send click 981 495
expect "hibernating is switched off without a question" at field
sleep 1
send click 981 495
expect "but not on" at question
send key Escape
expect "Escape leaves it off" at field
send click 981 495
expect "it asks again" at question
send key Return
expect "and Enter does it" at field
send key Escape
expect "the list is one step back" at list

# The other pages: the history, the energy and the health, then a way to sleep.
send key ctrl+Tab
# There is nothing to take before the energy is told.
sleep 1
send drag 700 300 600 300
expect "the energy is read with the hand" at field
send key Escape
send click 240 505
expect "a press on a row stays in the list" at list
sleep 1
send drag 645 154 700 154
expect "the idle time takes the hand" at field
send key Escape
expect "and lets it go" at list

# The search, and the settings.
send type lid
expect "a word finds what is about it" rows 2
send key Escape
expect "Escape shows everything again" rows 7
send click 381 46
expect "the gear opens the settings" at field
send key Escape

# There is one panel at a time.
send click 158 696
expect "another button opens Time and weather" which time-weather
send click 220 696
expect "and its own this one" which battery
expect "with the keyboard" grabbing true
expect "as a list" at list
sized "that is narrow again" 453x656
send type b
expect "that hears keys" at search
send key Escape; send key Escape
expect "Escape in the empty search closes it" panel false
"$SHE3LIST" open battery > /dev/null
expect "it can be asked for by name" which battery
send click 1150 300
expect "a press outside closes it" closed Outside
send type b; send key Return
same "the other window got no other key" "$(cat "$typed")" b
