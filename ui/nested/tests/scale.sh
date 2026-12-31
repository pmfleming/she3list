# Sizes at a fractional scale, as on the laptop's own screen.
hyprctl -q eval 'hl.monitor({ output = "", mode = "1920x1200@60", position = "auto", scale = 1.25 })'; sleep 0.7
start
expect "our size is right" monitor "WAYLAND-1 1536x960"
expect "canary: GPUI's is still wrong" gpui-size 960x600
hyprctl -q eval 'hl.monitor({ output = "", mode = "1920x1200@60", position = "auto", scale = 1.5 })'
hyprctl -q reload > /dev/null
sleep 1
same "Hyprland is back at the configured scale" "$(hyprctl monitors -j | jq -r '.[0].scale')" 1
expect "a changed scale is noticed" monitor "WAYLAND-1 1280x720"
