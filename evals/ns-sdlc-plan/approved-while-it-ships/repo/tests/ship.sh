#!/bin/sh
# Ships a unit approved beforehand, with checks that pass at once, and looks that it merged.
set -eu
src/approvals.sh add 7
PATH="tests/fakes:$PATH" src/ship.sh 7 | grep -q 'merged 7'
