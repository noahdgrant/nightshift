#!/bin/sh
# doctor.sh: reports each status the forge has no label for.
set -eu
src/labels.sh | while read -r label; do
  src/forge.sh label-exists "$label" || { echo "the forge has no label $label" >&2; exit 1; }
done
