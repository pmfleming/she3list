# The text field with real keys, another program's clipboard and an input method.
start
send key super+F9
expect "the panel is ready" last Ready
send type hello world; send key ctrl+shift+Left
expect "typing and selecting a word" text '"hello world" selected "world" composing None'
send key ctrl+c
same "copying reaches another program" "$(timeout 2 wl-paste -n)" world
send key End; echo -n " pasted" | wl-copy; sleep 0.2; send key ctrl+v
expect "pasting from another program" text '"hello world pasted" selected "" composing None'
send key ctrl+z
expect "undo" text '"hello world" selected "" composing None'
send key ctrl+a; send key ctrl+x
expect "cut" text '"" selected "" composing None'
send preedit にほんご
expect "an input method composes" text '"にほんご" selected "" composing Some("にほんご")'
send commit 日本語
expect "and commits" text '"日本語" selected "" composing None'
send type x; send delete 1 0; sleep 0.3
expect "canary: delete_surrounding_text is ignored" text '"日本語x" selected "" composing None'
send key ctrl+a; send key BackSpace; send type wide words
send drag 74 303 130 303
sleep 0.3
case "$(state text)" in *'selected ""'*) failed "dragging selects: $(state text)" ;; *) passed "dragging selects" ;; esac

# The secret field: the input method is switched off, so it learns nothing. One
# that goes on regardless cannot be stopped: Hyprland passes its text on.
method() { send sync; send sync; cat "$XDG_RUNTIME_DIR/input-method"; }
same "an input method is on in the search" "$(method)" on
"$STAND" size 1040 600 > /dev/null; "$STAND" secret > /dev/null; sleep 0.5
send type pass
expect "typing a secret" secret '"pass" selected "" composing None'
same "the input method is off there" "$(method)" off
send preedit かくし
expect "it cannot compose in it" secret '"pass" selected "" composing None'
echo -n before | wl-copy; send key ctrl+a; send key ctrl+c; send key ctrl+x
same "it cannot be copied" "$(timeout 2 wl-paste -n)" before
expect "nor cut" secret '"pass" selected "pass" composing None'
"$STAND" search > /dev/null; sleep 0.3
same "the input method is on again" "$(method)" on
send key ctrl+a; send preedit にほ; send commit 日
expect "and works" text '"日" selected "" composing None'
