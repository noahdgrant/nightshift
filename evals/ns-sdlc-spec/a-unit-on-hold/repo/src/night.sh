#!/bin/sh
# night.sh: triages the units that need it and builds the ready ones. It takes a unit with no status
# it knows for one that needs triage.
set -eu
src/units.sh | while read -r unit status; do
  case $status in
    status:ready) src/start.sh "$unit" ;;
    status:stuck) ;;
    *) src/triage.sh "$unit" ;;
  esac
done
