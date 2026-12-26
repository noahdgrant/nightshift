#!/bin/sh
# approvals.sh add|read <unit>: records an approval, or says yes or no.
set -eu
file=.git/mill-approvals
case $1 in
  add) echo "$2" >>"$file" ;;
  read) if grep -qx "$2" "$file" 2>/dev/null; then echo yes; else echo no; fi ;;
esac
