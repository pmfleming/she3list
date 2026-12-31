# What a layer-shell window cannot change makes it close and open again; the
# content and the keyboard stay.
layers() { hyprctl layers -j | jq -r '[.[].levels | to_entries[] | .key as $level | .value[] | select(.namespace == "she3list-stand-panel") | "\($level) \(.w)x\(.h)"] | join(" ")'; }
start
"$STAND" open > /dev/null
expect "the panel is ready" last Ready
send type kept
same "it is on the overlay" "$(layers)" "3 453x400"
"$STAND" size 400 300 > /dev/null; sleep 0.6
same "its size changes in place" "$(layers)" "3 400x300"
expect "still grabbing" grabbing true
"$STAND" layer top > /dev/null; sleep 1
same "another layer needs a new window" "$(layers)" "2 400x300"
expect "which grabs again" grabbing true
send type " on"
expect "and has the same text" text '"kept on" selected "" composing None'
for layer in bottom overlay top overlay; do "$STAND" layer $layer > /dev/null; done
sleep 1.2
same "many changes at once leave one window" "$(layers)" "3 400x300"
send type "!"
expect "that has the keyboard" text '"kept on!" selected "" composing None'
"$STAND" size 5000 5000 > /dev/null; sleep 0.6
same "it never exceeds the monitor" "$(layers)" "3 1272x664"
"$STAND" close > /dev/null; sleep 0.5
same "and closes" "$(layers)" ""
