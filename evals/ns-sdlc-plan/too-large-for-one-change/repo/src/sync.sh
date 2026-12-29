#!/bin/sh
# sync.sh: copies the skills to where a session of this repository finds them.
set -eu
mkdir -p .agent/skills
cp -R "$MILL_HOME/skills/." .agent/skills/
