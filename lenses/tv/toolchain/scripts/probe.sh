# probe: which Rust features can Aeneas translate?
#
# usage: probe --probes DIR --proofs PROOF_REPO --out OUT_DIR [--jobs N]
#
# Translates every DIR/*.rs on its own and compiles the result with Lean. Prints
# a table with one line per file:
#   provable     translated in full; the Lean model compiles
#   needs-model  translated, but something it calls came out as an axiom, so a
#                proof about it cannot pass the axiom gate until it is modelled
#   rejected     Charon or Aeneas refused at least one item
#   broken       the generated Lean does not compile
# Always exits 0 when it could run: this is a survey, not a gate.

usage() { echo "probe: $1" >&2; echo "usage: probe --probes DIR --proofs PROOF_REPO --out OUT_DIR [--jobs N]" >&2; exit 3; }
probes="" proofs="" out="" jobs=3
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || usage "$1 needs a value"
  case "$1" in
    --probes) probes="$(realpath "$2")" ;;
    --proofs) proofs="$(realpath "$2")" ;;
    --out) out="$2" ;;
    --jobs) jobs="$2" ;;
    *) usage "unknown option $1" ;;
  esac
  shift 2
done
[ -d "$probes" ] && [ -d "$proofs" ] && [ -n "$out" ] || usage "missing or wrong directories"
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
out="$(realpath "$out")"
mkdir -p "$out/ws/.lake" "$out/rows"
cp "$proofs/lakefile.toml" "$proofs/lake-manifest.json" "$proofs/lean-toolchain" "$out/ws/"
cp "$AENEAS_LEAN/package-overrides.json" "$out/ws/.lake/"
chmod -R u+w "$out/ws"
LEAN_PATH="$(cd "$out/ws" && lake env printenv LEAN_PATH)"
export LEAN_PATH OUT="$out" LEAN_NUM_THREADS=2

one() {
  local f="$1" n d verdict why="" crc=0 arc=0 lrc=0
  n="$(basename "$f" .rs)" d="$OUT/$n"
  mkdir -p "$d/lean"
  (cd "$d" && charon rustc --preset=aeneas --dest-file "$d/$n.llbc" -- --crate-type=lib --edition=2024 "$f") >"$d/charon.log" 2>&1 || crc=$?
  if [ -s "$d/$n.llbc" ]; then
    aeneas -backend lean -dest "$d/lean" "$d/$n.llbc" >"$d/aeneas.log" 2>&1 || arc=$?
  else
    arc=-1
  fi
  local model=("$d"/lean/*.lean)
  if [ -s "${model[0]}" ]; then
    (cd "$d" && lean "${model[0]}") >"$d/lean.log" 2>&1 || lrc=$?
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
export -f one
printf '%s\0' "$probes"/*.rs | xargs -0 -P "$jobs" -I{} bash -c 'one "$1"' _ {}
cat "$out"/rows/* >"$out/probes.tsv"
cut -f1-3 "$out/probes.tsv" | gawk -F'\t' '{ printf "%-12s %-20s %s\n", $2, $1, $3 }' | sort
