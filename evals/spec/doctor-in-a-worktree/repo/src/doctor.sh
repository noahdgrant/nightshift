#!/bin/sh
# doctor.sh: checks that the repository is ready for mill.
set -eu
cd "$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")"
[ -f mill.toml ] || { echo "there is no mill.toml" >&2; exit 1; }
[ -f AGENTS.md ] || { echo "there is no AGENTS.md" >&2; exit 1; }
src/env.sh check mill.toml
