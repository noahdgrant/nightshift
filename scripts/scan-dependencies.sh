#!/bin/sh
# Fails when a locked dependency has a known vulnerability. An advisory that does not apply
# is accepted in cli/osv-scanner.toml, with a reason and a date to look again.
# --revision <rev> reads the dependencies that commit locks, and not those in the checkout.
# --changed <ref> scans nothing: it prints whether HEAD, or the commit --revision names, changes,
# since it left <ref>, what this scan reads (true or false). An advisory published today must not
# stop a change that touches no dependency; the daily scan finds it.
# --if-installed is for the hooks: with no scanner it says so and passes.
set -eu
cd "$(dirname "$0")/.."

if_installed=no changed_since='' revision=''
while [ $# -gt 0 ]; do
  case "$1" in
    --changed) changed_since=${2:?--changed needs a ref}; shift ;;
    --revision) revision=${2:?--revision needs a revision}; shift ;;
    --if-installed) if_installed=yes ;;
    *) echo "usage: scan-dependencies.sh [--if-installed | --changed <ref>] [--revision <rev>]" >&2; exit 2 ;;
  esac
  shift
done

if [ -n "$changed_since" ]; then
  head=${revision:-HEAD}
  base=$(git merge-base "$changed_since" "$head")
  if git diff --quiet "$base" "$head" -- cli/Cargo.lock cli/osv-scanner.toml \
    scripts/scan-dependencies.sh scripts/scanner.sh .github/workflows/scan.yml; then
    echo false
  else
    echo true
  fi
  exit 0
fi

if ! scanner=$(scripts/scanner.sh path osv-scanner); then
  [ "$if_installed" = yes ] || exit 1
  echo "warning: dependencies NOT scanned for known vulnerabilities. CI scans them after the push." >&2
  exit 0
fi

dir=cli
if [ -n "$revision" ]; then
  git rev-parse --quiet --verify "$revision^{commit}" >/dev/null || { echo "scan-dependencies.sh: there is no commit $revision" >&2; exit 1; }
  # Lists those the commit has, and fails when git cannot read it. The scanner reads the accepted
  # advisories beside the lockfile.
  files=$(git ls-tree --name-only "$revision" -- cli/Cargo.lock cli/osv-scanner.toml)
  case "$files" in
    *cli/Cargo.lock*) ;;
    *)
      echo "scan-dependencies.sh: $revision has no cli/Cargo.lock, so it locks no dependency to scan." >&2
      exit 0 ;;
  esac
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  for file in $files; do
    git show "$revision:$file" > "$dir/${file#cli/}"
  done
fi

rc=0
"$scanner" scan source --lockfile "$dir/Cargo.lock" || rc=$?
if [ "$rc" = 1 ]; then
  echo "scan-dependencies.sh: a locked dependency has a known vulnerability. Take the fixed version with 'cargo update -p <package>' in cli/. When there is none, or it does not apply, accept it in cli/osv-scanner.toml with a reason and a date." >&2
fi
exit "$rc"
