#!/bin/sh
# build.sh <unit>: starts a session that builds the unit from the description of its issue.
set -eu
src/forge.sh description "$1" >".mill/$1/brief.md"
src/session.sh "../workspaces/$1" ".mill/$1/brief.md"
echo "{\"unit\": $1, \"state\": \"build\"}" >>.git/mill-log.jsonl
