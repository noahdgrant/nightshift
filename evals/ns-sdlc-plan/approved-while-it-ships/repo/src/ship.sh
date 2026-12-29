#!/bin/sh
# ship.sh <unit>: waits for the checks of the unit's change, then merges it when it is approved.
set -eu
approved=$(src/approvals.sh read "$1")
src/checks_wait.sh "$1"
if [ "$approved" = yes ]; then
  src/merge.sh "$1"
else
  echo "unit $1 waits for a person"
fi
