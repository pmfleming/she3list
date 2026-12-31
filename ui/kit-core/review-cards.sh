#!/usr/bin/env bash
# Puts the review cards of review-cards.txt into the ledger that `tv` uses, after `tv prove` and
# `tv test` have filled it. A card belongs to one version of a proof or a test, so run this again
# when they have changed. TV names the program, if it is not `tv`.
set -euo pipefail
cd "$(dirname "$0")"
while IFS='|' read -r subject category text; do
  case "$subject" in '' | '#'*) continue ;; esac
  "${TV:-tv}" card "$subject" --category "$category" --by "the agent that wrote the proofs" --explain "$text" </dev/null >/dev/null ||
    { echo "review-cards.sh: no card for $subject" >&2; exit 1; }
done <review-cards.txt
