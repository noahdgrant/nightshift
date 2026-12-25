#!/bin/sh
# Fails when a locked dependency has a known vulnerability. An advisory that does not apply
# is accepted in cli/osv-scanner.toml, with a reason and a date to look again.
# --changed <ref> scans nothing: it prints whether HEAD changes, since it left <ref>, what
# this scan reads (true or false). An advisory published today must not stop a change that
# touches no dependency; the daily scan finds it.
# --if-installed is for the hooks: with no scanner it says so and passes.
set -eu
cd "$(dirname "$0")/.."

if_installed=no
case "${1-}" in
  '') ;;
  --changed)
    base=$(git merge-base "$2" HEAD)
    if git diff --quiet "$base" HEAD -- cli/Cargo.lock cli/osv-scanner.toml \
      scripts/scan-dependencies.sh scripts/scanner.sh .github/workflows/scan.yml; then
      echo false
    else
      echo true
    fi
    exit 0
    ;;
  --if-installed) if_installed=yes ;;
  *) echo "usage: scan-dependencies.sh [--if-installed | --changed <ref>]" >&2; exit 2 ;;
esac

if ! scanner=$(scripts/scanner.sh path osv-scanner); then
  [ "$if_installed" = yes ] || exit 1
  echo "warning: dependencies NOT scanned for known vulnerabilities. CI scans them after the push." >&2
  exit 0
fi

rc=0
"$scanner" scan source --lockfile cli/Cargo.lock || rc=$?
if [ "$rc" = 1 ]; then
  echo "scan-dependencies.sh: a locked dependency has a known vulnerability. Take the fixed version with 'cargo update -p <package>' in cli/. When there is none, or it does not apply, accept it in cli/osv-scanner.toml with a reason and a date." >&2
fi
exit "$rc"
