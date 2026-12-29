#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

printf 'one\ntwo' >"$dir/two lines"
[ "$(./count.sh "$dir/two lines")" = 2 ]
: >"$dir/empty"
[ "$(./count.sh "$dir/empty")" = 0 ]

status=0
said=$(./count.sh "$dir/none" 2>&1) || status=$?
[ "$status" -eq 1 ]
[ "$said" = "count.sh: cannot read $dir/none" ]

status=0
said=$(./count.sh 2>&1) || status=$?
[ "$status" -eq 2 ]
[ "$said" = "usage: count.sh <file>" ]
