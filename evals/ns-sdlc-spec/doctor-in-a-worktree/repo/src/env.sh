#!/bin/sh
# env.sh check|print <mill.toml>: checks or prints the variables of `[run.env]`.
set -eu
table=$(sed -n '/^\[run\.env\]/,/^\[/p' "$2" | grep ' = ' || true)
case $1 in
  print) echo "$table" ;;
  check) if echo "$table" | grep -q '{unknown'; then echo "a value in [run.env] names nothing" >&2; exit 1; fi ;;
esac
