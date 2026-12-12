#!/usr/bin/env bash
# Family rule (from filepnt): every action is pinned to a full commit SHA,
# since a tag can be moved to other code. Local ./ actions are excepted.
# The value after `uses:` itself is judged, so a SHA in a comment after an
# unpinned reference does not pass it (audit 6).
set -euo pipefail
left=$(grep -HnE '^\s*-?\s*uses:' "${@:-.github/workflows/}"*.yml 2>/dev/null || true)
bad=$(printf '%s\n' "$left" | awk '
  NF == 0 { next }
  {
    line = $0
    if (match(line, /:[0-9]+:/)) line = substr(line, RSTART + RLENGTH)   # drop file:line:
    sub(/^[ \t]*-?[ \t]*uses:[ \t]*/, "", line)
    gsub(/["\047]/, "", line)
    split(line, word, /[ \t#]/)
    ref = word[1]
    if (ref ~ /^\.\// || ref ~ /@[0-9a-f]{40}$/) next
    print $0
  }')
if [ -n "$bad" ]; then
  echo "not pinned to a 40-character commit SHA:"
  echo "$bad"
  exit 1
fi
