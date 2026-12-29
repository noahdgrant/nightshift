#!/bin/sh
# doctor.sh: checks that the repository is ready for mill.
set -eu
[ -f mill.toml ] || { echo "there is no mill.toml" >&2; exit 1; }
[ -x .mill/check ] || { echo "there is no .mill/check" >&2; exit 1; }
