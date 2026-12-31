# The Audio panel in the shell, beside the others and with its made-up daemon.
# sized NAME WxH: waits until the window has that size.
sized() {
  for _ in $(seq 20); do [ "$(panel_size)" = "$2" ] && break; sleep 0.2; done
  same "$1" "$(panel_size)" "$2"
}
other_window
start_shell
send key super+o
expect "Super O opens the panel" panel true
expect "which is Audio" which audio
expect "it takes the keyboard" grabbing true
expect "the list has the marker" at list
expect "with every device and program" rows 7
sized "it opens as a list" 453x656

# Keys: from the list a letter first shows the page. Then the level, by steps and typed.
send key alt+l
sized "the first press of a letter only shows the page" 1040x656
expect "and leaves the marker in the list" at list
send key alt+l
expect "the second one is louder" at list
send key alt+t
expect "Alt T takes the level" at edit
send key Down; send key Down
send type 40
expect "digits belong to the level, not to the search" rows 7
send key Return
expect "Enter keeps it" at field
send key alt+t; send key Up; send key Escape
expect "Escape gives it back" at field
send key Escape
expect "and then goes to the list" at list

# The pointer: a wave, a pull, the switch under it, a program on the picture.
sleep 1
send click 880 366
expect "a press on the waves sets a level" at field
send drag 880 366 920 366
expect "and so does a pull that is let go" at field
send key Escape
expect "Escape goes back to the list" at list
send click 623 340
expect "a press on a program goes to its page" at list
send key alt+e
expect "where Alt E chooses a place" at edit
send key End; send key Return
expect "and Enter sends it there" at field
send key Escape
expect "back in the list" at list

# The search.
send type plover
expect "typing searches" rows 2
send key Escape
expect "Escape shows everything again" rows 7

# The microphone and the settings.
send key alt+w
expect "Alt W works in the search too" at search
send click 403 47
expect "the gear opens the settings" at field
send key Escape
expect "and Escape goes back to where it was" at search

# There is one panel at a time.
send click 34 696
expect "another button opens the sample" which sample
send click 158 696
expect "another one Time and weather" which time-weather
send click 220 696
expect "and its own this one" which audio
expect "with the keyboard" grabbing true
sized "as a list again" 453x656
send key super+o
expect "the shortcut closes it too" panel false
"$SHE3LIST" open audio > /dev/null
expect "it can be asked for by name" which audio
send click 1150 300
expect "a press outside closes it" closed Outside
send type b; send key Return
same "the other window got no other key" "$(cat "$typed")" b
