# Canary for GPUI's own pop-ups. When it fails, see "Remove when upstream has" in
# ui/README.md.
start --popup
send click 40 696
expect "a press on the bar" bar-presses 1
sleep 0.7
send type hello
expect "GPUI's pop-up gets the keyboard from a press" popup-text '"hello" selected "" composing None'
send key ctrl+a; send preedit にほんご; sleep 0.3
expect "canary: input methods do not work in it" popup-text '"hello" selected "hello" composing None'
