#!/bin/sh
# start.sh <unit>: makes the workspace of a unit and starts its session there.
set -eu
git worktree add -q "../workspaces/$1" -b "mill/$1"
src/exclude.sh .mill/
src/session.sh "../workspaces/$1" ".mill/$1/brief.md"
