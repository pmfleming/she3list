#!/usr/bin/env bash
# One entry point for the proof toolchain. Builds the pinned tools on first use.
#
#   ./check.sh lean CRATE_DIR --out DIR [options]   Rust -> Lean, kernel-checked
#   ./check.sh kani CRATE_DIR --out DIR [options]   bounded model checking
#   ./check.sh selftest --out DIR                   seeded bugs must be caught
#   ./check.sh probe --out DIR                      which Rust Aeneas accepts
#
# The proof repository is $SHE3LIST_PROOFS, or ../she3list-proofs beside the
# folder that holds this checkout. REPORT.md documents options, exit codes and
# the documents written to DIR.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
examples="$here/../examples"
proofs="${SHE3LIST_PROOFS:-}"
if [ -z "$proofs" ]; then
  for d in "$here"/../../../../she3list-proofs "$here"/../../../../../she3list-proofs; do
    [ ! -f "$d/lakefile.toml" ] || { proofs="$d"; break; }
  done
fi
need_proofs() { [ -n "$proofs" ] || { echo "check.sh: set SHE3LIST_PROOFS to the proof repository" >&2; exit 3; }; }
run() { local tool="$1"; shift; exec nix run --cores 6 -j 2 "$here#$tool" -- "$@"; }
case "${1:-}" in
  lean) shift; need_proofs; run lean-check --proofs "$proofs" "$@" ;;
  kani) shift; run kani-check "$@" ;;
  selftest) shift; need_proofs; run selftest --examples "$examples" --proofs "$proofs" "$@" ;;
  probe) shift; run probe --probes "$examples/aeneas-probes" "$@" ;;
  *) sed -n '2,12p' "${BASH_SOURCE[0]}" >&2; exit 3 ;;
esac
