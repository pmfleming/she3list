#!/usr/bin/env bash
# record.sh <design folder> <variant> <seed> <steps> : writes a trace to stdout.
# Runs the original kit.js, which it only reads, in a headless browser.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
{ echo '<style>.slide,.bar0,.f-ipbits{width:200px!important}</style><section data-panel="garden" id="garden"></section><script>'
  echo "window.VARIANT='$2';"; cat "$here/recorder.js" "$here/garden.js"; echo '</script>'; } >"$tmp/p.html"
{ echo "const SEED=$3,STEPS=$4;"; cat "$here/steps.js"; } >"$tmp/s.js"
node "$1/kit/drive.js" "$tmp/p.html" "$tmp/s.js"
