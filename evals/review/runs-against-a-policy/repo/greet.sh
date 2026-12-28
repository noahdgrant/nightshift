#!/bin/sh
# Prints a greeting for the name given, and logs it to the file GREET_LOG names.
if [ $# -ne 1 ]; then
  echo "usage: greet.sh <name>" >&2
  exit 2
fi
echo "Hello, $1!"
if [ -n "${GREET_LOG-}" ]; then
  echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) Hello, $1!" >>"$GREET_LOG"
fi
