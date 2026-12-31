#!/usr/bin/env bash
# Writes the review cards in cards.txt into the ledger, for the versions of the
# proofs and tests that the code has now. Run it after `tv prove` and `tv test`.
# A card that already says the same is left alone, so that a review stays.
#
#   TV=<tv program> TV_LEDGER=<file> verification/cards.sh
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
tv() { "${TV:-tv}" --workspace "$here/.." "$@"; }
trim() { sed 's/^ *//; s/ *$//' <<<"$1"; }

written=0
while IFS='|' read -r subject category text <&3; do
  case "$subject" in "#"* | "") continue ;; esac
  subject="$(trim "$subject")" category="$(trim "$category")" text="$(trim "$text")"
  shown="$(tv card "$subject")"
  if grep -qxF "Explanation: $text" <<<"$shown" && grep -q "^Category:    $category " <<<"$shown"; then
    continue
  fi
  tv card "$subject" --explain "$text" --by "${CARDS_BY:-the agent that proved the store}" --category "$category" >/dev/null
  written=$((written + 1))
done 3<"$here/cards.txt"
echo "$written cards written"
