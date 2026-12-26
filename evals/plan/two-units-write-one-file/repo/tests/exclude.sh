#!/bin/sh
# Adds two patterns one after the other and looks that both are there.
set -eu
src/exclude.sh a/
src/exclude.sh b/
grep -qx a/ .git/info/exclude
grep -qx b/ .git/info/exclude
