# lean-check: Rust crate -> Charon -> Aeneas -> Lean, checked by the kernel.
#
# usage: lean-check --request DIR --out OUT_DIR [--proof FILE] [--patch FILE]
#        lean-check --toolchain
#
#   --request      the folder that `tv request` wrote: source and statements
#   --out          where every document goes; must not exist, or be empty
#   --proof        the proof; without one the run stops after the generated files
#   --patch        apply this patch to a copy of the crate first (a mutant)
#   --toolchain    print what a toolchain hash covers, and check nothing
#
# Exit codes: 0 proved. 1 not proved: a gate rejected it. 2 the Rust could not
# be translated. 3 bad usage, or a tool is broken. OUT_DIR/result.json always
# says which stage stopped the run, except on exit 3 before it starts.
#
# Everything runs on copies inside OUT_DIR, so runs can go in parallel.

CHECK=lean
USAGE="usage: lean-check --request DIR --out OUT_DIR [--proof FILE] [--patch FILE] | --toolchain"
proof=""
while [ $# -gt 0 ]; do
  case "$1" in
    --toolchain) print_toolchain; exit 0 ;;
    --request | --out | --patch | --proof)
      [ $# -ge 2 ] || usage "$1 needs a value"
      case "$1" in
        --request) request="$2" ;;
        --out) out="$2" ;;
        --patch) patch="$(realpath -- "$2")" || usage "no such patch: $2" ;;
        --proof) proof="$(realpath -- "$2")" || usage "no such proof: $2" ;;
      esac
      shift 2
      ;;
    *) usage "unknown option $1" ;;
  esac
done
take_places
ns="$(ask .namespace)" module="$(ask .module)"
[[ "$module" =~ ^[A-Z][A-Za-z0-9]*$ ]] || usage "bad module name '$module'"

proved='[]' # the theorems that passed every gate, set at the very end
finish() { # verdict stage exit-code message
  local axioms='[]' unmodelled='[]' rests='[]' extra
  [ ! -s "$out/unmodelled.txt" ] || unmodelled="$(jq -Rn '[inputs]' "$out/unmodelled.txt")"
  [ ! -s "$out/axioms.txt" ] || axioms="$(jq -Rn '[inputs]' "$out/axioms.txt")"
  [ ! -s "$out/rests_on.jsonl" ] || rests="$(jq -n '[inputs]' "$out/rests_on.jsonl")"
  extra="$(jq -n --arg model "$(sha "$out/Model.lean")" --arg spec "$(sha "$out/Spec.lean")" --arg proof "$(sha "$out/Proof.lean")" \
    --argjson axioms "$axioms" --argjson unmodelled "$unmodelled" --argjson rests "$rests" --slurpfile asked "$out/request.json" --argjson proved "$proved" \
    '{proved: $proved, axioms_report: $axioms, unmodelled: $unmodelled, rests_on: $rests, units: $asked[0].units,
      sha256: {model: $model, spec: $spec, proof: $proof}}')"
  result "$@" "$extra"
  rm -rf "$out/workspace/.lake" "$out/spec-workspace" "$out/rests_on.jsonl" "$out/rests_on.raw"
  if [ "$3" = 0 ]; then
    echo "PROVED $name: $(ask '.contracts | length') contracts, checked by the kernel ($out/result.json)"
  else
    echo "NOT PROVED $name: $2: $4 ($out/result.json)" >&2
  fi
  exit "$3"
}

# --- 1. The request: source and hand-written Lean are what it says they are ----
take_source
cp -r "$request/lean/." "$out/"
chmod -R u+w "$out"
{ ask '"\(.spec_sha256)  Spec.lean"'; ask '.units[] | "\(.sha256)  \(.file)"'; } >"$out/units.sha256"
(cd "$out" && sha256sum --check --strict --quiet units.sha256) >"$out/log/request.log" 2>&1 ||
  finish error request 3 "a Lean file in the request is not the one it names; see log/request.log"
rm "$out/units.sha256"
ask ".contracts[] | \"$ns.\" + .theorem" >"$out/theorems.txt"
[ -s "$out/theorems.txt" ] || finish error request 3 "the request has no contracts"

# --- 2. Rust -> LLBC -> Model.lean ---------------------------------------------
take_cargo_home
cargo_args=(--lib --locked)
[ "$(ask .without_default_features)" != true ] || cargo_args+=(--no-default-features)
charon_run() { (cd "$crate" && CARGO_TARGET_DIR="$out/target" charon cargo --preset=aeneas --dest-file "$out/$ns.llbc" -- "${cargo_args[@]}"); }
stage charon charon_run || finish unsupported charon 2 "Charon rejected the crate; see log/charon.log"
[ -s "$out/$ns.llbc" ] || finish unsupported charon 2 "Charon wrote no output"
rm -rf "$out/target" "$out/cargo-home"

mkdir "$out/aeneas"
stage aeneas aeneas -no-progress-bar -backend lean -namespace "$ns" -dest "$out/aeneas" "$out/$ns.llbc" ||
  finish unsupported aeneas 2 "Aeneas rejected the crate; see log/aeneas.log"
generated=("$out"/aeneas/*.lean)
[ ${#generated[@]} = 1 ] && [ -s "${generated[0]}" ] || finish unsupported aeneas 2 "expected one generated file, got: ${generated[*]}"
# A call Aeneas has no model for comes out as an axiom. A hand-written model takes
# its place if the request has one; otherwise it is harmless until a proof relies
# on it, and then the axiom gate refuses the proof.
ask '.units[] | select(.kind == "model") | "\(.name)\t\(.module)"' >"$out/models.tsv"
gawk -f "$MODELS_AWK" -v table="$out/models.tsv" -v left="$out/unmodelled.txt" "${generated[0]}" >"$out/Model.lean" ||
  finish error models 3 "the hand-written models could not be put in place"
rm -r "$out/aeneas" "$out/models.tsv"

# --- 3. The statements compile, and what they rest on, before any proof is near -
# The Lake files come from the toolchain, not from the folder with the proofs.
workspace() { # folder
  mkdir -p "$1/$module" "$1/.lake"
  sed "s/@MODULE@/$module/g" "$WORKSPACE/lakefile.toml" >"$1/lakefile.toml"
  cp "$WORKSPACE/lake-manifest.json" "$1/"
  cp "$out/Model.lean" "$out/Spec.lean" "$1/$module/"
  for d in Definitions Models; do [ ! -d "$out/$d" ] || cp -r "$out/$d" "$1/$module/"; done
  chmod -R u+w "$1"
}
# Lean can run code while it loads or elaborates a file, so it runs in a sandbox.
sandboxed() { # folder command...
  local ws="$1"; shift
  bwrap --ro-bind / / --tmpfs /home --tmpfs /root --tmpfs /run --tmpfs /tmp --dev /dev --proc /proc \
    --bind "$ws" "$ws" --chdir "$ws" --clearenv --setenv PATH "$PATH" --setenv HOME /tmp --setenv LAKE_CACHE_DIR "" \
    --setenv LEAN_NUM_THREADS "$LEAN_NUM_THREADS" --unshare-all --die-with-parent --new-session --cap-drop ALL "$@"
}
spec_ws="$out/spec-workspace"
workspace "$spec_ws"
sed "s/@MODULE@/$module/g" "$RESTS_ON_LEAN" >"$spec_ws/RestsOn.lean"
cp "$out/theorems.txt" "$spec_ws/"
sandboxed "$spec_ws" true || finish error sandbox 3 "the sandbox does not work here"
stage spec sandboxed "$spec_ws" lake build "$module.Spec" ||
  finish unsupported spec-build 2 "the generated model or a statement does not compile; see log/spec.log"
# Lean prints its errors to the same place, and those belong into the log.
rests_on() {
  sandboxed "$spec_ws" lake env lean RestsOn.lean >"$out/rests_on.raw" || { cat "$out/rests_on.raw"; return 1; }
  mv "$out/rests_on.raw" "$out/rests_on.jsonl"
}
stage rests-on rests_on || finish error rests-on 3 "what the statements rest on could not be listed; see log/rests-on.log"
[ "$(wc -l <"$out/rests_on.jsonl")" = "$(wc -l <"$out/theorems.txt")" ] || finish error rests-on 3 "expected one line per contract in rests_on"
rm -rf "$spec_ws"

# --- 4. A workspace with nothing in it but the generated files and the proof --
[ -s "$proof" ] || finish rejected proof-missing 1 "there is no proof yet"
cp "$proof" "$out/Proof.lean"
chmod u+w "$out/Proof.lean"
ws="$out/workspace"
workspace "$ws"
cp "$out/Proof.lean" "$ws/$module/"

# --- 5. Quick source guard. The comparator below is the real gate; this one
#        refuses, by name, things a proof has no business containing.
guard() {
  local bad='(^|[^A-Za-z0-9_.])(sorry|admit|native_decide|axiom|unsafe|implemented_by|extern|csimp|run_cmd|run_elab|run_meta|initialize|#eval|debug\.[A-Za-z.]+|bv_decide)([^A-Za-z0-9_]|$)'
  if grep -nE "$bad" "$out/Proof.lean"; then
    echo "the lines above use something a proof may not use"; return 1
  fi
  if ! grep -qxE "import $module\.Model" "$out/Proof.lean" || grep -qE '^ *(public |meta |private )*import .*\.Spec' "$out/Proof.lean"; then
    echo "Proof.lean must import $module.Model and must not import any Spec"; return 1
  fi
}
stage guard guard || finish rejected guard 1 "Proof.lean contains something forbidden; see log/guard.log"

# A contract without a theorem is not proved, and that is no reason to refuse the
# others. This search only decides what the comparator is asked about: a theorem
# that it misses counts as missing, and one that it finds has still to pass. It
# may be written with its full name, from inside another namespace.
: >"$out/present.txt"
missing=()
while read -r full; do
  if grep -qE "^theorem (_root_\.$ns\.)?${full#"$ns."}( |:|\$)" "$out/Proof.lean"; then echo "$full" >>"$out/present.txt"; else missing+=("${full#"$ns."}"); fi
done <"$out/theorems.txt"
[ -s "$out/present.txt" ] || finish rejected theorem-missing 1 "the proof has no theorem for any contract"
mv "$out/present.txt" "$out/theorems.txt"

# --- 6. The comparator: builds and exports specification and proof in a sandbox,
#        checks that every theorem states exactly what the specification states
#        about the same definitions, allows the three standard axioms only, and
#        replays the proofs through Lean's kernel, the same kernel built with a
#        hardened allocator, and two separately written checkers.
jq -Rn --arg m "$module" '{
    challenge_module: ($m + ".Spec"), solution_module: ($m + ".Proof"),
    theorem_names: [inputs],
    permitted_axioms: ["propext", "Classical.choice", "Quot.sound"]}' \
  "$out/theorems.txt" >"$ws/comparator.json"
compare() { (cd "$ws" && lake comparator --paranoid --json >"$out/comparator.json"); }
rc=0
stage comparator compare || rc=$?
jq -r '.report | [.. | objects | select(has("judgement") and has("output"))] | .[] | .output | (.proc? // empty | .stdout, .stderr), (.str? // empty | if type == "object" then .string else . end)' \
  "$out/comparator.json" >"$out/log/comparator-output.log" 2>/dev/null || true
if [ $rc = 2 ] || ! jq -e .judgement "$out/comparator.json" >/dev/null 2>&1; then
  finish error comparator 3 "the comparator could not run; see log/comparator.log"
fi
if [ $rc != 0 ]; then
  why="$(jq -r '.report | def bad: .judgement == "failure";
    if .resolve_dependencies | bad then "workspace" elif (.build_challenge | bad) or (.export_challenge | bad) then "spec-build"
    elif .build_solution | bad then "proof-build"
    elif .export_solution | bad then "theorem-missing"
    elif any(.compare_statements[]; bad) then "statement-mismatch"
    elif .check_axioms | bad then "axioms" else "kernel" end' "$out/comparator.json")"
  case "$why" in
    workspace) finish error workspace 3 "the Lean workspace could not be loaded; see comparator.json" ;;
    spec-build) finish unsupported spec-build 2 "the generated model or specification does not compile; see log/comparator-output.log" ;;
    proof-build) finish rejected proof-build 1 "the proof does not compile; see log/comparator-output.log" ;;
    theorem-missing) finish rejected theorem-missing 1 "a contract has no theorem of that name; see comparator.json" ;;
    statement-mismatch) finish rejected statement-mismatch 1 "a theorem differs from its contract, or is about different definitions; see comparator.json" ;;
    axioms) finish rejected axioms 1 "a proof uses a non-standard axiom; see comparator.json" ;;
    *) finish rejected kernel 1 "a kernel rejected the proof; see comparator.json" ;;
  esac
fi
# Never trust an exit code alone: the run must have been sandboxed, and every
# comparison and kernel must have said yes.
jq -e '.judgement == "accepted" and .sandboxed and (.report |
    ([.build_challenge, .export_challenge, .build_solution, .export_solution, .check_axioms] | all(.judgement == "success"))
    and (.compare_statements | length >= 1 and all(.[]; .judgement == "success"))
    and (.kernel_reports | length >= 4 and all(.[]; .judgement == "success")))' \
  "$out/comparator.json" >/dev/null || finish error comparator 3 "the comparator's report is incomplete"

# --- 7. `#print axioms`, for people and for the ledger ------------------------
{
  echo "import $module.Proof"
  sed 's/^/#print axioms /' "$out/theorems.txt"
} >"$ws/Audit.lean"
# In a sandbox, because loading a compiled proof can run code from it.
audit() { sandboxed "$ws" lake env lean Audit.lean >"$out/axioms.raw" 2>&1; }
stage axioms audit || finish error axioms 3 "#print axioms failed; see axioms.raw"
# Lean wraps long lists; put each theorem on one line.
gawk '/^'"'"'/ { if (l) print l; l = $0; next } { sub(/^ +/, " "); l = l $0 } END { if (l) print l }' "$out/axioms.raw" >"$out/axioms.txt"
rm "$out/axioms.raw"
[ "$(wc -l <"$out/axioms.txt")" = "$(wc -l <"$out/theorems.txt")" ] || finish error axioms 3 "expected one axiom list per contract"
if grep -vE "^'[^']+' (does not depend on any axioms|depends on axioms: \[((propext|Classical\.choice|Quot\.sound)(, )?)+\])$" "$out/axioms.txt" >"$out/log/axioms-rejected.log"; then
  finish rejected axioms 1 "a proof uses a non-standard axiom; see log/axioms-rejected.log"
fi
rm "$out/log/axioms-rejected.log"
rm -rf "$ws/.lake"
proved="$(jq -Rn '[inputs]' "$out/theorems.txt")"
[ ${#missing[@]} = 0 ] || finish rejected theorem-missing 1 "the contracts without a theorem in the proof are not proved: ${missing[*]}"
finish proved complete 0 "every contract is proved"
