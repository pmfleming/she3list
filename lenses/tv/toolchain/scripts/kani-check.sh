# kani-check: run every Kani harness of a crate and refuse vacuous results.
#
# usage: kani-check --request DIR --out OUT_DIR [--patch FILE] [--timeout SECONDS]
#        kani-check --toolchain
#
# --request is the folder that `tv request` wrote; --toolchain prints what a
# toolchain hash covers, and checks nothing.
#
# Exit codes: 0 every harness verified and every cover satisfied. 1 a harness or
# a cover failed, or there are no harnesses. 2 the crate does not compile under
# Kani, or it reached something Kani does not support. 3 bad usage or a broken
# tool. OUT_DIR/result.json says which, except on exit 3 before the run starts.

CHECK=kani
USAGE="usage: kani-check --request DIR --out OUT_DIR [--patch FILE] [--timeout SECONDS] | --toolchain"
timeout=600
while [ $# -gt 0 ]; do
  case "$1" in
    --toolchain) print_toolchain; exit 0 ;;
    --request | --out | --patch | --timeout)
      [ $# -ge 2 ] || usage "$1 needs a value"
      case "$1" in
        --request) request="$2" ;;
        --out) out="$2" ;;
        --patch) patch="$(realpath -- "$2")" || usage "no such patch: $2" ;;
        --timeout) timeout="$2" ;;
      esac
      shift 2
      ;;
    *) usage "unknown option $1" ;;
  esac
done
take_places

finish() { # verdict stage exit-code message
  local harnesses='[]' summary='null'
  if [ -s "$out/kani.json" ]; then
    harnesses="$(jq '[.harnesses[]? | {name, file, line, outcome, properties: .n_properties, failed: [.failed_properties[]? | .description],
      covers: {total: .covers.total, satisfied: (.covers.satisfied | length)}, seconds: .resources.verification_time_s}]' "$out/kani.json")" || harnesses='[]'
    summary="$(jq '.summary' "$out/kani.json")" || summary=null
  fi
  result "$@" "$(jq -n --argjson harnesses "$harnesses" --argjson summary "$summary" '{harnesses: $harnesses, summary: $summary}')"
  if [ "$3" = 0 ]; then
    echo "VERIFIED $name: $(jq '.harnesses | length' "$out/result.json") harnesses ($out/result.json)"
  else
    echo "NOT VERIFIED $name: $2: $4 ($out/result.json)" >&2
  fi
  exit "$3"
}

take_source
take_cargo_home
kani_run() { (cd "$crate" && CARGO_TARGET_DIR="$out/target" timeout "$timeout" cargo-kani kani -Z export-json --export-json "$out/kani.json"); }
rc=0
stage kani kani_run || rc=$?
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
