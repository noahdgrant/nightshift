#!/bin/sh
# unit.sh stop|list [<unit>]: the commands on a unit.
set -eu
case $1 in
  list) src/forge.sh units ;;
  stop) src/stop.sh "$2" ;;
esac
