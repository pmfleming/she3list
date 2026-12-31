# The shell itself: its shortcut opens the panel, keys go through the engine, and
# Escape or a press outside closes it.
other_window
start_shell
expect "a bar" bars WAYLAND-1
expect "the shortcut is offered" shortcuts offered
send key super+F10
expect "the shortcut opens the panel" panel true
expect "and it takes the keyboard" grabbing true
expect "the list has the marker" at list
same "it is as wide as the page needs" "$(panel_size)" 1040x656

# Typing in the list searches. Only the engine knows that, and which rows are left.
send type fern
expect "typing goes to the search" at search
expect "the engine finds the row" rows 1
send key Escape
expect "Escape first empties the search" rows 7
expect "and leaves the panel open" panel true
send key Down

# A name is typed into a field, saved, and then found by the search.
for _ in 1 2 3 4 5 6 7; do send key Tab; done
expect "Tab goes to the fields" at field
send key Return
expect "Enter opens one" at edit
send key ctrl+a; send type Quartz; send key Return
expect "Enter saves it" at field
send key Escape
expect "Escape goes back to the list" at list
send type quartz
expect "what was typed is the name now" rows 1
send key Escape

# A question keeps Escape for itself.
send key alt+d
expect "a letter with Alt asks" at question
send key Escape
expect "Escape answers it, and the search has the caret again" at search
expect "and does not close the panel" panel true

# The page folds away, and the window follows.
send key Tab
expect "Tab leaves the search" at list
send key Left; sleep 0.4
same "the window is as narrow as the list" "$(panel_size)" 453x656
expect "it kept the keyboard" grabbing true
send key Right; sleep 0.4
same "and wide again" "$(panel_size)" 1040x656

# The engine passes Escape on from an empty search, and from a panel without rows.
# In the list the key is its own: it folds the page, and after that does nothing.
send key Escape; sleep 0.4
same "Escape in the list folds the page" "$(panel_size)" 453x656
send key Escape; sleep 0.4
expect "canary: a second Escape there does nothing, the engine keeps it" panel true
send key Up
expect "the search is over the first row" at search
send key Escape
expect "Escape closes the panel" closed Asked
expect "which is gone" panel false
send type a
send key super+F10
expect "it opens again" grabbing true
send type fern
expect "and still hears keys" rows 1
send click 200 500; sleep 0.3
expect "a press inside keeps it open" panel true
send click 1150 300
expect "a press outside closes it" closed Outside
send type b
send key super+F10; expect "the shortcut opens" panel true
send key super+F10; expect "and closes" panel false
send click 40 696
expect "the bar opens it" grabbing true
send click 40 696
expect "and closes it" panel false
send click 1150 300
send type c; send key Return
same "the other window got every key in between" "$(cat "$typed")" abc
