#!/bin/sh
# Prints the total of the numbers in a file, one number to a line.
if [ $# -ne 1 ] || [ ! -r "$1" ]; then
  echo "usage: total.sh <file>" >&2
  exit 2
fi
awk '/^[0-9]/ { total += $1 } END { print "Total: " total + 0 }' "$1"
