# probe: which Rust features can Aeneas translate?
#
# usage: probe --probes DIR --out OUT_DIR [--jobs N]
#
# Translates every DIR/*.rs on its own and compiles the result with Lean. Prints
# a table with one line per file:
#   provable     translated in full; the Lean model compiles
#   needs-model  translated, but something it calls came out as an axiom, so a
#                proof about it cannot pass the axiom gate until it is modelled
#   rejected     Charon or Aeneas refused at least one item
#   broken       the generated Lean does not compile
# Always exits 0 when it could run: this is a survey, not a gate.

usage() { echo "probe: $1" >&2; echo "usage: probe --probes DIR --out OUT_DIR [--jobs N]" >&2; exit 3; }
probes="" out="" jobs=3
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || usage "$1 needs a value"
  case "$1" in
    --probes) probes="$(realpath "$2")" ;;
    --out) out="$2" ;;
    --jobs) jobs="$2" ;;
    *) usage "unknown option $1" ;;
  esac
  shift 2
done
[ -d "$probes" ] && [ -n "$out" ] || usage "missing or wrong directories"
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
out="$(realpath "$out")"
mkdir -p "$out/ws/.lake" "$out/rows" "$out/functions"
sed "s/@MODULE@/Probe/g" "$WORKSPACE/lakefile.toml" >"$out/ws/lakefile.toml"
cp "$WORKSPACE/lake-manifest.json" "$out/ws/"
chmod -R u+w "$out/ws"
LEAN_PATH="$(cd "$out/ws" && lake env printenv LEAN_PATH)"
export LEAN_PATH OUT="$out" LEAN_NUM_THREADS=2

# One line per public function: which axioms it rests on, if any.
functions() {
  local d="$1" model="$2" ns
  ns="$(sed -n "s/^namespace //p" "$model" | head -n 1)"
  {
    echo "import Model"
    gawk -v ns="$ns" '/Visibility: public/ { p = 1; next } p && /^(noncomputable )?(def|axiom) / { sub(/^noncomputable /, ""); print "#print axioms " ns "." $2; p = 0 }' "$model"
  } >"$d/Functions.lean"
  (cd "$d" && LEAN_PATH="$d:$LEAN_PATH" lean Functions.lean) >"$d/functions.raw" 2>&1 || true
  gawk -v q="'" 'substr($0, 1, 1) == q { if (l) print l; l = $0; next } { sub(/^ +/, " "); l = l $0 } END { if (l) print l }' "$d/functions.raw" |
    sed -E "s/(propext|Classical\.choice|Quot\.sound)(, )?//g; s/, \]/]/; s/depends on axioms: \[(.*, )?sorryAx.*/is refused/; s/depends on axioms: \[\]/is provable/; s/does not depend on any axioms/is provable/; s/depends on axioms:/needs/" >"$OUT/functions/$(basename "$d")"
}

one() {
  local f="$1" n d verdict why="" crc=0 arc=0 lrc=0
  n="$(basename "$f" .rs)" d="$OUT/$n"
  mkdir -p "$d/lean"
  # Aeneas quotes the source path in a Lean comment, and a folder whose name
  # starts with a dash (`/-`) would open a nested one: keep the path relative.
  cp "$f" "$d/$n.rs"
  (cd "$d" && charon rustc --preset=aeneas --dest-file "$d/$n.llbc" -- --crate-type=lib --edition=2024 "$n.rs") >"$d/charon.log" 2>&1 || crc=$?
  if [ -s "$d/$n.llbc" ]; then
    aeneas -backend lean -dest "$d/lean" "$d/$n.llbc" >"$d/aeneas.log" 2>&1 || arc=$?
  else
    arc=-1
  fi
  local model=("$d"/lean/*.lean)
  if [ -s "${model[0]}" ]; then
    (cd "$d" && lean -o "$d/Model.olean" "${model[0]}") >"$d/lean.log" 2>&1 || lrc=$?
    [ $lrc != 0 ] || functions "$d" "${model[0]}"
    why="$(gawk '/^(noncomputable )?axiom /{ sub(/^noncomputable /, ""); print $2 }' "${model[0]}" | sort -u | head -n 8 | paste -sd' ')"
  else
    lrc=-1
  fi
  if [ $crc != 0 ] || [ $arc != 0 ]; then
    verdict=rejected
    why="$(cat "$d/charon.log" "$d/aeneas.log" 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | grep -aiE '^ *(\[Error\]|error|uncaught)' | sort -u | head -n 3 | cut -c1-200 | paste -sd'~')"
  elif [ $lrc != 0 ]; then
    verdict=broken
    why="$(grep -a error "$d/lean.log" | head -n 2 | sed 's/^[^ ]*lean:/line /' | cut -c1-200 | paste -sd'~')"
  elif [ -n "$why" ]; then
    verdict=needs-model
  else
    verdict=provable
  fi
  printf '%s\t%s\t%s\t%s\n' "$n" "$verdict" "$(sed -n '1s/^\/\/! Probe: //p' "$f")" "$why" >"$OUT/rows/$n"
}
export -f one functions
printf '%s\0' "$probes"/*.rs | xargs -0 -P "$jobs" -I{} bash -c 'one "$1"' _ {}
cat "$out"/rows/* >"$out/probes.tsv"
cat "$out"/functions/* >"$out/functions.txt"
cut -f1-3 "$out/probes.tsv" | gawk -F'\t' '{ printf "%-12s %-20s %s\n", $2, $1, $3 }' | sort
