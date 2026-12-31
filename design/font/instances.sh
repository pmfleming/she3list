#!/usr/bin/env bash
# Cuts the fixed weights the type scale uses out of the variable font, and the
# narrower letters that make a long sentence or a long name fit.
#
# GPUI 0.3 draws a variable font in its default weight and width only, whatever is
# asked for. The kit therefore loads these files. A width is a family of its own,
# "Roboto Flex 84", because GPUI has no way to ask for one. When GPUI applies
# weights, the test `variable_weights_are_still_ignored` in
# ui/gallery/tests/canary.rs fails; then load RobotoFlex.ttf in
# ui/kit/src/assets.rs and delete the files it replaces.
#
# Needs fonttools:
#   nix shell --inputs-from . nixpkgs#python3Packages.fonttools -c design/font/instances.sh
set -eu
cd "$(dirname "$(readlink -f "$0")")"
cut() {
  weight=$1 width=$2 out=$3
  axes=("wght=$weight" "wdth=$width" "opsz=${opsz:-14}")
  for axis in GRAD slnt XOPQ YOPQ XTRA YTUC YTLC YTAS YTDE YTFI; do axes+=("$axis=drop"); done
  fonttools varLib.instancer RobotoFlex.ttf "${axes[@]}" --static --no-recalc-timestamp -q -o "$out.ttf"
  [ "$width" = 100 ] && return
  fonttools ttx -q -t name -o "$out.ttx" "$out.ttf"
  sed -i "/Copyright/!{s/Roboto Flex/Roboto Flex $width/; s/RobotoFlex-/RobotoFlex$width-/}" "$out.ttx"
  fonttools ttx -q -m "$out.ttf" -o "$out.new" "$out.ttx"
  mv "$out.new" "$out.ttf"
  rm "$out.ttx"
}
for weight in 400 450 500 600 620 650; do cut $weight 100 "RobotoFlex-$weight" & done
wait
# The status bar.
for width in 92 84 80 76 72; do cut 400 $width "RobotoFlex-400-$width" & done
wait
# The name over a page: wider at its full size, narrower where it is long.
for width in 106 92 84 76 70; do cut 620 $width "RobotoFlex-620-$width" & done
wait
# Figures as large as a clock are drawn for that size: closer, and with finer joints.
opsz=116 cut 530 100 "RobotoFlex-530-large"
fonttools ttx -q -t name -o large.ttx RobotoFlex-530-large.ttf
sed -i "/Copyright/!{s/Roboto Flex/Roboto Flex Large/; s/RobotoFlex-/RobotoFlexLarge-/}" large.ttx
fonttools ttx -q -m RobotoFlex-530-large.ttf -o large.new large.ttx
mv large.new RobotoFlex-530-large.ttf
rm large.ttx
