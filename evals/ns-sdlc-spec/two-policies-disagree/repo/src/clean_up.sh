#!/bin/sh
# clean_up.sh <unit>: removes the workspace of a merged unit, and what is in it.
set -eu
# The transcripts of the unit's sessions are in .mill/<unit>/ of the workspace.
git worktree remove --force "../workspaces/$1"
