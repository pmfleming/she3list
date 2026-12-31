#!/usr/bin/env bash
# One entry point for the proof toolchain. Builds the pinned tools on first use.
#
#   ./check.sh lean CRATE_DIR --out DIR [options]   Rust -> Lean, kernel-checked
#   ./check.sh kani CRATE_DIR --out DIR [options]   bounded model checking
#   ./check.sh selftest --out DIR                   seeded bugs must be caught
#   ./check.sh probe --out DIR                      which Rust Aeneas accepts
#
# These run a checker and write its documents to DIR. They record nothing: that
# is what `tv prove` does. The proof repository is $TV_PROOFS, or
# ../she3list-proofs beside a folder above this checkout. For `lean`, the proof is
# its <Crate>/Proof.lean unless --proof names another. REPORT.md documents options,
# exit codes and the documents.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
examples="$here/../examples"
proofs="${TV_PROOFS:-}"
if [ -z "$proofs" ]; then
  for d in "$here"/../../../../she3list-proofs "$here"/../../../../../she3list-proofs; do
    [ ! -f "$d/lakefile.toml" ] || { proofs="$d"; break; }
  done
fi
need_proofs() { [ -n "$proofs" ] || { echo "check.sh: set TV_PROOFS to the proof repository" >&2; exit 3; }; }
run() { local tool="$1"; shift; nix run --cores 6 -j 2 "$here#$tool" -- "$@"; }

# The contracts reach a checker through a folder that `tv` writes.
request=""
trap '[ -z "$request" ] || rm -rf "$request"' EXIT
request() { # lean|kani CRATE_DIR
  [ $# = 2 ] && [ -f "$2/Cargo.toml" ] || { echo "check.sh: name a folder with a crate" >&2; exit 3; }
  request="$(mktemp -d)"
  nix run "$here#tv" -- --workspace "$2" request "$1" "$request" >&2 || exit 3
}
case "${1:-}" in
  lean)
    request lean "${2:-}"
    shift 2
    if [[ " $* " != *" --proof "* ]]; then
      need_proofs
      module="$(sed -n 's/^  "module": "\(.*\)",$/\1/p' "$request/request.json")"
      [ ! -f "$proofs/$module/Proof.lean" ] || set -- --proof "$proofs/$module/Proof.lean" "$@"
    fi
    run lean-check --request "$request" "$@"
    ;;
  kani) request kani "${2:-}"; shift 2; run kani-check --request "$request" "$@" ;;
  selftest) shift; need_proofs; run selftest --examples "$examples" --proofs "$proofs" "$@" ;;
  probe) shift; run probe --probes "$examples/aeneas-probes" "$@" ;;
  *) sed -n '2,15p' "${BASH_SOURCE[0]}" >&2; exit 3 ;;
esac
