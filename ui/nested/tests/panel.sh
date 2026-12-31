# A panel takes the keyboard, closes on a press outside, and gives it back.
other_window
start
expect "a permit is given" permit true
send key super+F9
expect "a global shortcut opens the panel" panel true
expect "and it takes the keyboard" grabbing true
send type inside
expect "typing arrives" text '"inside" selected "" composing None'
send click 200 640
sleep 0.3
expect "a press inside keeps it open" panel true
send click 1000 300
expect "a press outside closes it" last "Closed(Outside)"
send key super+F9
expect "it opens again" last Ready
presses=$(state bar-presses)
send click 40 696
expect "the bar can be pressed while it is open" bar-presses $((presses + 1))
expect "and closes it" last "Closed(Asked)"
expect "nothing is grabbed" grabbing false
send click 40 696
expect "the bar opens it" last Ready
send key Escape
expect "Escape closes it" last "Closed(Asked)"
send click 1000 300
send type back; send key Return
same "the window under it has the keyboard again" "$(cat "$typed")" back
