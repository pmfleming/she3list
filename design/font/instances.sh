#!/usr/bin/env bash
# Cuts the fixed weights the type scale uses out of the variable font.
#
# GPUI 0.3 draws a variable font in its default weight only, whatever weight is
# asked for. The kit therefore loads these files. When GPUI applies weights, the
# test `variable_weights_are_still_ignored` in ui/gallery/tests/canary.rs fails;
# then load RobotoFlex.ttf in ui/kit/src/assets.rs and delete the files and this
# script.
#
# Needs fonttools:
#   nix shell --inputs-from . nixpkgs#python3Packages.fonttools -c design/font/instances.sh
set -eu
cd "$(dirname "$(readlink -f "$0")")"
for weight in 400 450 500 600 620 650; do
  axes=("wght=$weight" opsz=14)
  for axis in GRAD wdth slnt XOPQ YOPQ XTRA YTUC YTLC YTAS YTDE YTFI; do axes+=("$axis=drop"); done
  fonttools varLib.instancer RobotoFlex.ttf "${axes[@]}" --static -q -o "RobotoFlex-$weight.ttf" &
done
wait
