#!/bin/sh
# session.sh <workspace> <prompt file>: runs one session in a workspace and waits for it. It is killed
# when it runs out of time, and its transcript is kept.
set -eu
cd "$1"
timeout "${MILL_SESSION_SECONDS:-3600}" agent --prompt "$2" >"$2.transcript"
