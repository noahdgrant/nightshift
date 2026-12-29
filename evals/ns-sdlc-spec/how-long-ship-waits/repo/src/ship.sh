#!/bin/sh
# ship.sh <unit> [--ci-timeout-seconds <n>]: waits for the checks of the unit's change, then merges.
set -eu
unit=$1
wait=1800
[ "${2-}" = --ci-timeout-seconds ] && wait=$3
first_check=300
every=30
src/checks_wait.sh "$unit" "$wait" "$first_check" "$every"
src/merge.sh "$unit"
