#!/bin/sh
# night.sh: triages the units that need it and builds the ready ones.
set -eu
src/forge.sh units | while read -r unit status; do
  case $status in
    status:ready) src/start.sh "$unit" ;;
    status:stuck) ;;
    *) src/triage.sh "$unit" ;;
  esac
done
