# The shell runs once. Hyprland would send each press of the shortcut to both.
start_shell
"$SHE3LIST" 2> "$XDG_RUNTIME_DIR/said"
same "a second one ends at once" $? 3
case "$(cat "$XDG_RUNTIME_DIR/said")" in *"runs already"*) passed "and says why" ;; *) failed "it said $(cat "$XDG_RUNTIME_DIR/said")" ;; esac
same "one is running" "$(pgrep -cx she3list)" 1
expect "the first still answers" panel false
send key super+F10
expect "one press opens the panel" panel true
"$SHE3LIST" toggle > /dev/null
expect "the running one can be asked instead" panel false

# Ten at once, while none runs.
"$SHE3LIST" quit > /dev/null; wait $shell
same "it ends well when asked" $? 0
ten=()
for _ in 1 2 3 4 5 6 7 8 9 10; do "$SHE3LIST" >&2 & ten+=($!); done
sleep 2.5
same "of ten that start together one stays" "$(pgrep -cx she3list)" 1
expect "and works" shortcuts offered

# A crash leaves its files, and they are no hindrance.
kill -9 "${ten[@]}" 2> /dev/null; sleep 0.3
same "none is left" "$(pgrep -cx she3list)" 0
same "its socket is still there" "$(ls "$XDG_RUNTIME_DIR" | grep -c '^she3list-.*\.sock$')" 1
start_shell
expect "after a crash it starts again" shortcuts offered
send key super+F10
expect "and opens" panel true
