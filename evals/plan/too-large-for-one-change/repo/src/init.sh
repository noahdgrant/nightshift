#!/bin/sh
# init.sh: sets a repository up: mill.toml, AGENTS.md and the skills.
set -eu
[ -f mill.toml ] || echo '[run]' >mill.toml
[ -f AGENTS.md ] || echo '# Agents' >AGENTS.md
src/sync.sh
