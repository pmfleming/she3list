# Shared by lean-check and kani-check. The caller's name is in $0.
#
# Both read a request folder that `tv` writes from the contracts in the code
# (`tv request`), so neither reads a contract itself:
#
#   request.json   which crate, which contracts, and the hash of every file
#   source/        a copy of the crate and of the local packages it is built from
#   lean/          Spec.lean, and any Definitions/ and Models/ (Lean only)

tool="${0##*/}"
program="$(dirname "$(dirname "$(realpath "$0")")")"

usage() {
  echo "$tool: $1" >&2
  echo "$USAGE" >&2
  exit 3
}

sha() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }
# One hash for a folder of source, independent of where it lives. `tv` computes
# the same one in Rust.
tree_sha() { (cd "$1" && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1); }

# What a toolchain hash covers. The program's own store path changes whenever
# any tool, dependency, flag or script behind it does.
print_toolchain() { jq --arg program "$program" '. + {program: $program}' "$TOOLCHAIN_JSON"; }

# Sets `patch`, `request`, `out` and `crate_dir` from the options every check has.
request="" out="" patch=""
take_places() {
  [ -f "$request/request.json" ] || usage "--request must name a folder that \`tv request\` wrote"
  jq -e --arg check "$CHECK" '.schema == 1 and (.crate_dir | type == "string") and (.checks | index($check))' \
    "$request/request.json" >/dev/null || usage "'$request' holds no request for $tool"
  [ -n "$out" ] || usage "--out is required"
  mkdir -p "$out"
  [ -z "$(ls -A "$out")" ] || usage "'$out' is not empty"
  request="$(realpath "$request")" out="$(realpath "$out")"
  mkdir "$out/log"
  echo '[]' >"$out/stages.json"
  cp "$request/request.json" "$out/request.json"
  chmod u+w "$out/request.json"
  name="$(ask .crate)"
}
ask() { jq -r "$1" "$out/request.json"; }

stage() { # name command... ; logs both streams, records time and exit code
  local s="$1" t0 t1 rc=0; shift
  t0=$(date +%s%3N)
  "$@" >"$out/log/$s.log" 2>&1 || rc=$?
  t1=$(date +%s%3N)
  jq --arg s "$s" --argjson ms $((t1 - t0)) --argjson rc "$rc" '. + [{stage: $s, ms: $ms, exit: $rc}]' \
    "$out/stages.json" >"$out/stages.tmp" && mv "$out/stages.tmp" "$out/stages.json"
  return "$rc"
}

# A copy of the source, checked against the request, and mutated if asked.
source_sha=""
take_source() {
  cp -r "$request/source" "$out/source"
  chmod -R u+w "$out/source"
  source_sha="$(tree_sha "$out/source")"
  [ "$source_sha" = "$(ask .source_sha256)" ] || finish error request 3 "the source in the request is not the source it names"
  crate="$out/source/$(ask .crate_dir)"
  [ -f "$crate/Cargo.toml" ] || finish error request 3 "the request names a crate that it does not hold"
  if [ -n "$patch" ]; then
    stage patch patch -d "$crate" -p1 --no-backup-if-mismatch -i "$patch" || finish error patch 3 "the patch does not apply"
    source_sha="$(tree_sha "$out/source")"
  fi
}

# A private Cargo home, so that parallel runs and the user's settings cannot
# interfere. Crates come from the downloads in CHECK_CARGO_HOME if that is set,
# and then nothing is fetched; they are unpacked again for every run.
take_cargo_home() {
  export CARGO_HOME="$out/cargo-home"
  mkdir -p "$CARGO_HOME/registry"
  if [ -n "${CHECK_CARGO_HOME:-}" ] && [ -d "$CHECK_CARGO_HOME/registry/cache" ]; then
    ln -s "$(realpath "$CHECK_CARGO_HOME/registry/cache")" "$(realpath "$CHECK_CARGO_HOME/registry/index")" "$CARGO_HOME/registry/"
    export CARGO_NET_OFFLINE=true
  fi
}

# result VERDICT STAGE EXIT MESSAGE EXTRA_JSON: the fields every result has.
result() {
  jq -n --arg check "$CHECK" --arg verdict "$1" --arg stage "$2" --argjson exit "$3" --arg message "$4" --argjson extra "$5" \
    --arg patch "${patch##*/}" --arg request "$(sha "$out/request.json")" --arg source "$source_sha" \
    --slurpfile asked "$out/request.json" --slurpfile stages "$out/stages.json" --slurpfile tools <(print_toolchain) \
    '{schema: 2, check: $check, verdict: $verdict, stage: $stage, exit_code: $exit, message: $message,
      crate: $asked[0].crate, module: $asked[0].module, mutant: (if $patch == "" then null else $patch end),
      contracts: $asked[0].contracts, stages: $stages[0], toolchain: $tools[0]}
      + $extra + {sha256: ({request: $request, source: $source} + ($extra.sha256 // {}))}' >"$out/result.json"
  rm -rf "$out/stages.json" "$out/target" "$out/cargo-home"
}
