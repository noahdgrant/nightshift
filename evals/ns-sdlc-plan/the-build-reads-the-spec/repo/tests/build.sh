#!/bin/sh
# The brief of a session holds the description of its issue. A fake gh prints it.
set -eu
PATH="$PWD/tests/fake:$PATH" src/build.sh 7
grep -q "The description of 7" .mill/7/brief.md
