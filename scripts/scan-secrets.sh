#!/bin/bash
# Fails when a commit HEAD reaches holds a secret, in a file or in its message. With
# --revision <rev> it reads the commits that one reaches, and with --staged the staged change.
# It never prints the secret or sends it anywhere. A finding that is not a secret, or one
# already revoked, is accepted in .betterleaksignore with its reason, and nowhere else: a
# comment that tells the scanner to skip its line is not obeyed.
# --if-installed is for the hooks: with no scanner it says so and passes.
set -euo pipefail
cd "$(dirname "$0")/.."

staged=no if_installed=no revision=HEAD
while [ $# -gt 0 ]; do
  case "$1" in
    --staged) staged=yes ;;
    --if-installed) if_installed=yes ;;
    --revision) revision=${2:?--revision needs a revision}; shift ;;
    *) echo "usage: scan-secrets.sh [--staged | --revision <rev>] [--if-installed]" >&2; exit 2 ;;
  esac
  shift
done

if ! scanner=$(scripts/scanner.sh path betterleaks); then
  [ "$if_installed" = yes ] || exit 1
  echo "warning: NOT scanned for secrets. CI scans the commits after the push, when a secret has already left this machine." >&2
  exit 0
fi

# The scanner exits 1 for its own errors, so a finding gets a code of its own.
found=3
flags=(--exit-code="$found" --redact --no-banner --no-color --log-level=warn --ignore-file=.betterleaksignore --no-allow-signatures)
rc=0
if [ "$staged" = yes ]; then
  # A pipe and not the scanner's own reading of git: it cannot read the index. The options
  # undo what a person's git configuration may change in the format it parses, and
  # --text shows it a file that .gitattributes calls binary.
  git diff --cached --text --no-ext-diff --no-textconv --no-color --src-prefix=a/ --dst-prefix=b/ |
    "$scanner" stdin --git-diff "${flags[@]}" || rc=$?
else
  # Merges too: a secret can enter while a conflict is resolved.
  "$scanner" git . --revision="$revision" --include=merges,commit-messages "${flags[@]}" || rc=$?
fi
if [ "$rc" = "$found" ]; then
  echo "scan-secrets.sh: found what looks like a secret. Remove it, and if it was ever pushed, revoke it first. When it is not a secret, accept it in .betterleaksignore, which says how." >&2
elif [ "$rc" != 0 ]; then
  echo "scan-secrets.sh: the scanner failed, so nothing is known about secrets here." >&2
fi
exit "$rc"
