#!/bin/sh
# approvals.sh add <unit>: records an approval, one writer at a time.
set -eu
file=$(git rev-parse --git-common-dir)/mill-approvals
exec 9>"$file.lock"
flock 9
{ cat "$file" 2>/dev/null || true; echo "$2"; } >"$file.new"
mv "$file.new" "$file"
