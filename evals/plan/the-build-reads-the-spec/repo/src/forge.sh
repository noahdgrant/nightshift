#!/bin/sh
# forge.sh <what> <unit>: reads an issue. The forge's own command prints JSON.
set -eu
case "$1" in
description) gh issue view "$2" --json body --jq .body ;;
*) echo "forge.sh: no such thing: $1" >&2 && exit 2 ;;
esac
