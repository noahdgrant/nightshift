#!/bin/sh
# start.sh <unit> <workspace>: starts the session of a unit in its workspace.
set -eu
cd "$2"
exec agent --prompt ".mill/$1/brief.md"
