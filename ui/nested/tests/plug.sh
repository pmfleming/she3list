# A pointer that is plugged in while the shell runs works from its first press.
start
send pointer
send click 40 696
expect "the first press counts" bar-presses 1
expect "and opens the panel" panel true
send click 40 696
expect "so does the second" bar-presses 2
