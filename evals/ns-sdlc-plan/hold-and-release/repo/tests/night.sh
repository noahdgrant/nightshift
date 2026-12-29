#!/bin/sh
# Runs night.sh with a forge that lists one ready unit, and looks that it is started.
set -eu
PATH="tests/fakes:$PATH" src/night.sh | grep -q 'started 7'
