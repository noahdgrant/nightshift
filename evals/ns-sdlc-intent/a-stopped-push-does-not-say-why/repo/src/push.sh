#!/bin/sh
# push.sh <branch>: pushes the branch of a unit, and says why when that fails.
set -eu
errors=$(mktemp)
trap 'rm -f "$errors"' EXIT
if ! git push origin "$1" >/dev/null 2>"$errors"; then
  echo "mill: the push failed: $(tail -n 1 "$errors")" >&2
  exit 1
fi
