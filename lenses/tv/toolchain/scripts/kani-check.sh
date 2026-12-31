# kani-check: run every Kani harness of a crate and refuse vacuous results.
#
# usage: kani-check CRATE_DIR --out OUT_DIR [--patch FILE] [--timeout SECONDS]
#
# Exit codes: 0 every harness verified and every cover satisfied. 1 a harness or
# a cover failed, or there are no harnesses. 2 the crate does not compile under
# Kani, or it reached something Kani does not support. 3 bad usage or a broken
# tool. OUT_DIR/result.json says which, except on exit 3 before the run starts.

usage() {
  echo "kani-check: $1" >&2
  echo "usage: kani-check CRATE_DIR --out OUT_DIR [--patch FILE] [--timeout SECONDS]" >&2
  exit 3
}

crate="" out="" patch="" timeout=600
while [ $# -gt 0 ]; do
  case "$1" in
    --out | --patch | --timeout)
      [ $# -ge 2 ] || usage "$1 needs a value"
      case "$1" in
        --out) out="$2" ;;
        --patch) patch="$(realpath -- "$2")" || usage "no such patch: $2" ;;
        --timeout) timeout="$2" ;;
      esac
      shift 2
      ;;
    -*) usage "unknown option $1" ;;
    *) [ -z "$crate" ] || usage "more than one crate"; crate="$1"; shift ;;
  esac
done
[ -f "$crate/Cargo.toml" ] || usage "'$crate' has no Cargo.toml"
[ -n "$out" ] || usage "--out is required"
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
crate="$(realpath "$crate")" out="$(realpath "$out")"
name="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$crate/Cargo.toml" | head -n 1)"
tree_sha() { (cd "$1" && find . -type f -not -path './target/*' -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1); }

cp -r "$crate" "$out/crate"
chmod -R u+w "$out/crate"
rm -rf "$out/crate/target"
mkdir "$out/log"
crate_sha="$(tree_sha "$out/crate")"

finish() { # verdict stage exit-code message
  local harnesses='[]' summary='null'
  if [ -s "$out/kani.json" ]; then
    harnesses="$(jq '[.harnesses[] | {name, file, line, outcome, properties: .n_properties, failed: [.failed_properties[]? | .description],
      covers: {total: .covers.total, satisfied: (.covers.satisfied | length)}, seconds: .resources.verification_time_s}]' "$out/kani.json")"
    summary="$(jq '.summary' "$out/kani.json")"
  fi
  jq -n --arg verdict "$1" --arg stage "$2" --argjson exit "$3" --arg message "$4" --arg crate "$name" \
    --arg patch "${patch##*/}" --arg crate_sha "$crate_sha" --argjson ms "${ms:-0}" \
    --argjson harnesses "$harnesses" --argjson summary "$summary" --slurpfile tools "$TOOLCHAIN_JSON" \
    '{schema: 1, check: "kani", verdict: $verdict, stage: $stage, exit_code: $exit, message: $message, crate: $crate,
      mutant: (if $patch == "" then null else $patch end), sha256: {crate: $crate_sha}, ms: $ms,
      summary: $summary, harnesses: $harnesses, toolchain: $tools[0]}' >"$out/result.json"
  if [ "$3" = 0 ]; then
    echo "VERIFIED $name: $(jq '.harnesses | length' "$out/result.json") harnesses ($out/result.json)"
  else
    echo "NOT VERIFIED $name: $2: $4 ($out/result.json)" >&2
  fi
  exit "$3"
}

if [ -n "$patch" ]; then
  patch -d "$out/crate" -p1 --no-backup-if-mismatch -i "$patch" >"$out/log/patch.log" 2>&1 || finish error patch 3 "the patch does not apply"
  crate_sha="$(tree_sha "$out/crate")"
fi

# A private Cargo home, so that parallel runs and the user's settings cannot
# interfere. Set CHECK_CARGO_HOME to share one when crates have dependencies.
export CARGO_HOME="${CHECK_CARGO_HOME:-$out/cargo-home}"
t0=$(date +%s%3N)
rc=0
(cd "$out/crate" && CARGO_TARGET_DIR="$out/target" timeout "$timeout" cargo-kani kani -Z export-json --export-json "$out/kani.json") \
  >"$out/log/kani.log" 2>&1 || rc=$?
ms=$(($(date +%s%3N) - t0))
rm -rf "$out/target" "$out/cargo-home"
[ $rc != 124 ] || finish rejected timeout 1 "Kani did not finish within $timeout seconds"
jq -e '.schema_version and .run_state' "$out/kani.json" >/dev/null 2>&1 || finish unsupported compile 2 "Kani produced no report; see log/kani.log"

jq -e '.run_state == "COMPLETE" and .outcome.kind == "COMPLETED"' "$out/kani.json" >/dev/null || finish error kani 3 "Kani did not complete its run"
jq -e '.harnesses | length > 0' "$out/kani.json" >/dev/null || finish rejected no-harnesses 1 "there is nothing to check"
jq -e 'all(.harnesses[]; [.unsupported_constructs[]? | select(.status != "SUCCESS" and .status != "UNREACHABLE")] | length == 0)' "$out/kani.json" >/dev/null ||
  finish unsupported unsupported-construct 2 "a harness reaches something Kani does not support"
jq -e 'all(.harnesses[]; .outcome.verdict == "SUCCESS" and .n_failed == 0)' "$out/kani.json" >/dev/null || finish rejected harness 1 "a harness failed; see kani.json"
jq -e 'all(.harnesses[]; .covers | .total > 0 and (.satisfied | length) == .total)' "$out/kani.json" >/dev/null ||
  finish rejected cover 1 "a cover is missing or was not satisfied, so a harness may be vacuous"
[ $rc = 0 ] || finish error kani 3 "Kani exited with $rc although its report looks clean"
finish verified complete 0 "every harness holds and every cover is reached"
