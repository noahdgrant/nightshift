#!/bin/sh
# night.sh: runs each ready unit, one after the other.
set -eu
for unit in $(src/ready.sh); do
  src/start.sh "$unit" || echo "unit $unit is stuck" >&2
done
