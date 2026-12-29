#!/bin/sh
if [ $# -ne 1 ]; then
  echo "usage: count.sh <file>" >&2
  exit 2
fi
if [ ! -f "$1" ] || [ ! -r "$1" ]; then
  echo "count.sh: cannot read $1" >&2
  exit 1
fi
awk 'END { print NR }' <"$1"
