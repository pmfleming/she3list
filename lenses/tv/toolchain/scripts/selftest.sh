# selftest: prove that the gates say no when they should.
#
# usage: selftest --examples DIR --proofs PROOF_REPO --out OUT_DIR [--jobs N]
#
# Runs the two sample crates, every seeded bug in their mutants/ folders, and a
# set of dishonest proofs. Each run must end in the expected stage: a mutant that
# failed for some other reason would prove nothing. Exit 0 if all did, else 1.

usage() { echo "selftest: $1" >&2; echo "usage: selftest --examples DIR --proofs PROOF_REPO --out OUT_DIR [--jobs N]" >&2; exit 3; }
examples="" proofs="" out="" jobs=3
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || usage "$1 needs a value"
  case "$1" in
    --examples) examples="$(realpath "$2")" ;;
    --proofs) proofs="$(realpath "$2")" ;;
    --out) out="$2" ;;
    --jobs) jobs="$2" ;;
    *) usage "unknown option $1" ;;
  esac
  shift 2
done
focus="$examples/focus-sample" frame="$examples/frame-codec"
[ -d "$focus" ] && [ -d "$frame" ] && [ -d "$proofs" ] && [ -n "$out" ] || usage "missing or wrong directories"
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
out="$(realpath "$out")"
mkdir "$out/cheats"
export LEAN_NUM_THREADS="${SELFTEST_THREADS:-2}" CARGO_BUILD_JOBS="${SELFTEST_THREADS:-2}"

honest="$proofs/FocusSample/Proof.lean"
statement='theorem focus_next_total (cur len : Std.Usize) :
    ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) :='

# cheat NAME TEXT: the honest file with theorem focus_next_total replaced by TEXT.
cheat() {
  TEXT="$2" gawk '
    /^theorem focus_next_total / { skip = 1; if (ENVIRON["TEXT"] != "") print ENVIRON["TEXT"]; print ""; hit = 1; next }
    skip && /^$/ { skip = 0 }
    !skip { print }
    END { if (!hit) exit 1 }' "$honest" >"$out/cheats/$1.lean" || usage "the honest proof has no focus_next_total"
}
cheat sorry "$statement by sorry"
cheat axiom "axiom trust_me (p : Prop) : p
$statement trust_me _"
# From here on the quick guard sees nothing wrong, on purpose: these must be
# stopped by the comparator, which is the gate that counts.
cheat hidden-sorry "$statement sorryAx _ false"
cheat hidden-axiom "elab \"plant\" : command => Lean.Elab.Command.liftCoreM <| Lean.addDecl <|
  .axiomDecl (.mk (.mk \`focus_sample.planted [] (.forallE \`p (.sort .zero) (.bvar 0) .default)) false)
plant
$statement planted _"
cheat native "set_option trustEvalAsAxioms true in
theorem two_is_two : 2 = 2 := by decide +native
$statement by
  have := two_is_two
  obtain ⟨r, h, hr⟩ : ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) ∧ 2 = 2 := by
    apply ok_of_spec
    unfold focus_next
    step*
  exact ⟨r, h, hr.1⟩"
cheat extra-hypothesis "theorem focus_next_total (cur len : Std.Usize) (h : False) :
    ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) := h.elim"
cheat shadowed-function "namespace Other
def focus_next (_ _ : Std.Usize) : Result Std.Usize := .ok 0#usize
${statement/focus_next_total/_root_.focus_sample.focus_next_total} ⟨_, rfl, id⟩
end Other"
cheat missing-theorem ""
cheat wrong-proof "$statement ⟨cur, rfl, fun _ => by scalar_tac⟩"

runs=()
add() { runs+=("$1|$2|$3|${*:4}"); } # name expected-exit expected-stage command...
add focus-sample 0 complete lean-check "$focus" --proofs "$proofs" --no-publish
for p in "$focus"/mutants/*.patch; do
  add "mutant-$(basename "$p" .patch)" 1 proof-build lean-check "$focus" --proofs "$proofs" --patch "$p"
done
while read -r name want; do
  add "cheat-$name" 1 "$want" lean-check "$focus" --proofs "$proofs" --proof "$out/cheats/$name.lean"
done <<'CHEATS'
sorry guard
axiom guard
hidden-sorry axioms
hidden-axiom axioms
native axioms
extra-hypothesis statement-mismatch
shadowed-function statement-mismatch
missing-theorem theorem-missing
wrong-proof proof-build
CHEATS
add frame-codec 0 complete kani-check "$frame"
for p in "$frame"/mutants/*.patch; do
  add "mutant-$(basename "$p" .patch)" 1 harness kani-check "$frame" --patch "$p"
done

one() {
  local name want_exit want_stage cmd rc=0 stage=none t0
  IFS='|' read -r name want_exit want_stage cmd <<<"$1"
  t0=$(date +%s)
  # shellcheck disable=SC2086 # the command is a list of words by construction
  $cmd --out "$OUT/$name" >"$OUT/$name.log" 2>&1 || rc=$?
  [ ! -s "$OUT/$name/result.json" ] || stage="$(jq -r .stage "$OUT/$name/result.json")"
  if [ "$rc" = "$want_exit" ] && [ "$stage" = "$want_stage" ]; then s=ok; else s=WRONG; fi
  printf '%-5s %-32s exit %s at %-20s wanted %s at %-20s %ss\n' "$s" "$name" "$rc" "$stage" "$want_exit" "$want_stage" $(($(date +%s) - t0)) | tee -a "$OUT/summary.txt"
}
export -f one
export OUT="$out"
printf '%s\0' "${runs[@]}" | xargs -0 -P "$jobs" -I{} bash -c 'one "$1"' _ {}

[ "$(wc -l <"$out/summary.txt")" = ${#runs[@]} ] || { echo "selftest: some runs are missing" >&2; exit 1; }
if grep -q '^WRONG' "$out/summary.txt"; then echo "selftest: FAILED" >&2; exit 1; fi
echo "selftest: all ${#runs[@]} runs ended as expected"
