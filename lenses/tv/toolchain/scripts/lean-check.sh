# lean-check: Rust crate -> Charon -> Aeneas -> Lean, checked by the kernel.
#
# usage: lean-check CRATE_DIR --proofs PROOF_REPO --out OUT_DIR
#                   [--module NAME] [--patch FILE] [--proof FILE] [--no-publish]
#
#   CRATE_DIR      the Rust crate, with contracts in its doc comments
#   --proofs       the proof repository; reads <NAME>/Proof.lean from it
#   --out          where every document goes; must not exist, or be empty
#   --module       Lean library name (default: the crate name in CamelCase)
#   --patch        apply this patch to a copy of the crate first (a mutant)
#   --proof        use this file instead of the repository's Proof.lean
#   --no-publish   do not write the generated Model.lean and Spec.lean back to
#                  the proof repository (implied by --patch and --proof)
#
# Exit codes: 0 proved. 1 not proved: a gate rejected it. 2 the Rust could not
# be translated. 3 bad usage, or a tool is broken. OUT_DIR/result.json always
# says which stage stopped the run, except on exit 3 before it starts.
#
# Everything runs on copies inside OUT_DIR, so runs can go in parallel.

usage() {
  echo "lean-check: $1" >&2
  echo "usage: lean-check CRATE_DIR --proofs PROOF_REPO --out OUT_DIR [--module NAME] [--patch FILE] [--proof FILE] [--no-publish]" >&2
  exit 3
}

crate="" proofs="" out="" module="" patch="" proof="" publish=1
while [ $# -gt 0 ]; do
  case "$1" in
    --proofs | --out | --module | --patch | --proof)
      [ $# -ge 2 ] || usage "$1 needs a value"
      case "$1" in
        --proofs) proofs="$2" ;;
        --out) out="$2" ;;
        --module) module="$2" ;;
        --patch) patch="$(realpath -- "$2")" || usage "no such patch: $2" ;;
        --proof) proof="$(realpath -- "$2")" || usage "no such proof: $2" ;;
      esac
      shift 2
      ;;
    --no-publish) publish=0; shift ;;
    -*) usage "unknown option $1" ;;
    *) [ -z "$crate" ] || usage "more than one crate"; crate="$1"; shift ;;
  esac
done
[ -z "$patch$proof" ] || publish=0
[ -f "$crate/Cargo.toml" ] || usage "'$crate' has no Cargo.toml"
[ -f "$crate/src/lib.rs" ] || usage "'$crate' has no src/lib.rs"
[ -f "$proofs/lakefile.toml" ] || usage "'$proofs' is not the proof repository"
[ -n "$out" ] || usage "--out is required"
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
crate="$(realpath "$crate")" proofs="$(realpath "$proofs")" out="$(realpath "$out")"

name="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$crate/Cargo.toml" | head -n 1)"
ns="${name//-/_}"
[ -n "$module" ] || module="$(gawk -v s="$ns" 'BEGIN { n = split(s, p, "_"); for (i = 1; i <= n; i++) printf "%s%s", toupper(substr(p[i],1,1)), substr(p[i],2) }')"
[[ "$module" =~ ^[A-Z][A-Za-z0-9]*$ ]] || usage "bad module name '$module'"
[ -n "$proof" ] || proof="$proofs/$module/Proof.lean"

mkdir "$out/log"
echo '[]' >"$out/stages.json"
sha() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }
# One hash for the whole crate source, independent of where it lives.
tree_sha() { (cd "$1" && find . -type f -not -path './target/*' -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1); }

finish() { # verdict stage exit-code message
  local contracts='[]' axioms='[]' unmodelled='[]'
  [ ! -s "$out/unmodelled.txt" ] || unmodelled="$(jq -Rn '[inputs]' "$out/unmodelled.txt")"
  [ ! -s "$out/contracts.tsv" ] || contracts="$(jq -Rn '[inputs | split("\t") | {id: .[0], theorem: .[1], function: .[2], source: .[3]}]' "$out/contracts.tsv")"
  [ ! -s "$out/axioms.txt" ] || axioms="$(jq -Rn '[inputs]' "$out/axioms.txt")"
  jq -n --arg verdict "$1" --arg stage "$2" --argjson exit "$3" --arg message "$4" \
    --arg crate "$name" --arg module "$module" --arg patch "${patch##*/}" \
    --arg crate_sha "$crate_sha" --arg model "$(sha "$out/Model.lean")" \
    --arg spec "$(sha "$out/Spec.lean")" --arg proof "$(sha "$out/Proof.lean")" \
    --argjson contracts "$contracts" --argjson axioms "$axioms" --argjson unmodelled "$unmodelled" \
    --slurpfile stages "$out/stages.json" --slurpfile tools "$TOOLCHAIN_JSON" \
    '{schema: 1, check: "lean", verdict: $verdict, stage: $stage, exit_code: $exit, message: $message,
      crate: $crate, module: $module, mutant: (if $patch == "" then null else $patch end),
      sha256: {crate: $crate_sha, model: $model, spec: $spec, proof: $proof},
      contracts: $contracts, axioms_report: $axioms, unmodelled: $unmodelled, stages: $stages[0], toolchain: $tools[0]}' \
    >"$out/result.json"
  rm -rf "$out/stages.json" "$out/target" "$out/cargo-home"
  if [ "$3" = 0 ]; then
    echo "PROVED $name: $(wc -l <"$out/contracts.tsv") contracts, checked by the kernel ($out/result.json)"
  else
    echo "NOT PROVED $name: $2: $4 ($out/result.json)" >&2
  fi
  exit "$3"
}

stage() { # name command... ; logs both streams, records time and exit code
  local s="$1" t0 t1 rc=0; shift
  t0=$(date +%s%3N)
  "$@" >"$out/log/$s.log" 2>&1 || rc=$?
  t1=$(date +%s%3N)
  jq --arg s "$s" --argjson ms $((t1 - t0)) --argjson rc "$rc" '. + [{stage: $s, ms: $ms, exit: $rc}]' \
    "$out/stages.json" >"$out/stages.tmp" && mv "$out/stages.tmp" "$out/stages.json"
  return "$rc"
}

# --- 1. A clean copy of the crate, mutated if asked ---------------------------
cp -r "$crate" "$out/crate"
chmod -R u+w "$out/crate"
rm -rf "$out/crate/target"
crate_sha="$(tree_sha "$out/crate")"
if [ -n "$patch" ]; then
  stage patch patch -d "$out/crate" -p1 --no-backup-if-mismatch -i "$patch" || finish error patch 3 "the patch does not apply"
  crate_sha="$(tree_sha "$out/crate")"
fi

# --- 2. Contracts -> Spec.lean ------------------------------------------------
# A private Cargo home, so that parallel runs and the user's settings cannot
# interfere. Set CHECK_CARGO_HOME to share one when crates have dependencies.
export CARGO_HOME="${CHECK_CARGO_HOME:-$out/cargo-home}"
contracts() {
  (cd "$out/crate" && find src -name "*.rs" -print0 | sort -z |
    xargs -0 gawk -f "$CONTRACTS_AWK" -v ns="$ns" -v model="$module.Model" -v index_file="$out/contracts.tsv" >"$out/Spec.lean")
}
stage contracts contracts || finish unsupported contracts 2 "the contracts could not be read; see log/contracts.log"

# --- 3. Rust -> LLBC -> Model.lean ---------------------------------------------
charon_run() { (cd "$out/crate" && CARGO_TARGET_DIR="$out/target" charon cargo --preset=aeneas --dest-file "$out/$ns.llbc"); }
stage charon charon_run || finish unsupported charon 2 "Charon rejected the crate; see log/charon.log"
[ -s "$out/$ns.llbc" ] || finish unsupported charon 2 "Charon wrote no output"
rm -rf "$out/target" "$out/cargo-home"

mkdir "$out/aeneas"
stage aeneas aeneas -backend lean -namespace "$ns" -dest "$out/aeneas" "$out/$ns.llbc" ||
  finish unsupported aeneas 2 "Aeneas rejected the crate; see log/aeneas.log"
generated=("$out"/aeneas/*.lean)
[ ${#generated[@]} = 1 ] && [ -s "${generated[0]}" ] || finish unsupported aeneas 2 "expected one generated file, got: ${generated[*]}"
mv "${generated[0]}" "$out/Model.lean"
rmdir "$out/aeneas"
# A call Aeneas has no model for comes out as an axiom. That is harmless until a
# proof relies on it, and then the axiom gate refuses the proof.
gawk '/^(noncomputable )?axiom / { sub(/^noncomputable /, ""); print $2 }' "$out/Model.lean" >"$out/unmodelled.txt"

if [ $publish = 1 ]; then
  mkdir -p "$proofs/$module"
  for f in Model Spec; do
    cmp -s "$out/$f.lean" "$proofs/$module/$f.lean" || cp "$out/$f.lean" "$proofs/$module/$f.lean"
  done
fi

# --- 4. A workspace with nothing in it but the generated files and the proof --
[ -s "$proof" ] || finish rejected proof-missing 1 "there is no proof at $proof"
cp "$proof" "$out/Proof.lean"
chmod u+w "$out/Proof.lean"
ws="$out/workspace"
mkdir -p "$ws/$module" "$ws/.lake"
# The Lake files come from the toolchain, not from the proof repository.
sed "s/@MODULE@/$module/g" "$WORKSPACE/lakefile.toml" >"$ws/lakefile.toml"
cp "$WORKSPACE/lake-manifest.json" "$ws/"
cp "$out/Model.lean" "$out/Spec.lean" "$out/Proof.lean" "$ws/$module/"
chmod -R u+w "$ws"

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

# --- 6. The comparator: builds and exports specification and proof in a sandbox,
#        checks that every theorem states exactly what the specification states
#        about the same definitions, allows the three standard axioms only, and
#        replays the proofs through Lean's kernel, the same kernel built with a
#        hardened allocator, and two separately written checkers.
jq -Rn --arg m "$module" --arg ns "$ns" '{
    challenge_module: ($m + ".Spec"), solution_module: ($m + ".Proof"),
    theorem_names: [inputs | split("\t") | $ns + "." + .[1]],
    permitted_axioms: ["propext", "Classical.choice", "Quot.sound"]}' \
  "$out/contracts.tsv" >"$ws/comparator.json"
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
  cut -f2 "$out/contracts.tsv" | while read -r t; do echo "#print axioms $ns.$t"; done
} >"$ws/Audit.lean"
# In a sandbox, because loading a compiled proof can run code from it.
audit() {
  bwrap --ro-bind / / --tmpfs /home --tmpfs /root --tmpfs /run --tmpfs /tmp --dev /dev --proc /proc \
    --bind "$ws" "$ws" --chdir "$ws" --clearenv --setenv PATH "$PATH" --setenv HOME /tmp --setenv LAKE_CACHE_DIR "" \
    --setenv LEAN_NUM_THREADS "$LEAN_NUM_THREADS" --unshare-all --die-with-parent --new-session --cap-drop ALL \
    lake env lean Audit.lean >"$out/axioms.raw" 2>&1
}
stage axioms audit || finish error axioms 3 "#print axioms failed; see axioms.raw"
# Lean wraps long lists; put each theorem on one line.
gawk '/^'"'"'/ { if (l) print l; l = $0; next } { sub(/^ +/, " "); l = l $0 } END { if (l) print l }' "$out/axioms.raw" >"$out/axioms.txt"
rm "$out/axioms.raw"
[ "$(wc -l <"$out/axioms.txt")" = "$(wc -l <"$out/contracts.tsv")" ] || finish error axioms 3 "expected one axiom list per contract"
if grep -vE "^'[^']+' (does not depend on any axioms|depends on axioms: \[((propext|Classical\.choice|Quot\.sound)(, )?)+\])$" "$out/axioms.txt" >"$out/log/axioms-rejected.log"; then
  finish rejected axioms 1 "a proof uses a non-standard axiom; see log/axioms-rejected.log"
fi
rm "$out/log/axioms-rejected.log"
rm -rf "$ws/.lake"
finish proved complete 0 "every contract is proved"
