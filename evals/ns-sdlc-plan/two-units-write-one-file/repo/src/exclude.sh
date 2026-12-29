#!/bin/sh
# exclude.sh <pattern>: adds the pattern to the exclude file all workspaces share, once.
set -eu
file=$(git rev-parse --git-common-dir)/info/exclude
lines=$(cat "$file" 2>/dev/null || true)
echo "$lines" | grep -qxF "$1" && exit 0
printf '%s\n%s\n' "$lines" "$1" >"$file"
