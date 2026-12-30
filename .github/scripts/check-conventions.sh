#!/usr/bin/env bash
# Checks a change request against one convention of AGENTS.md:
#
#   GH_TOKEN=... REPO=owner/name PR=12 .github/scripts/check-conventions.sh title|issue|one-commit|description
#
# Each workflow that calls it checks one. It needs only bash and gh, and reads everything from the
# forge as it is now, so a failed run that is run again sees what was fixed since. What an outsider
# wrote (a title, a commit's message, a branch's name) is only compared and printed. EVENT is the
# event of the workflow, `pull_request` when it is not set.
set -euo pipefail

sections=('Evidence' 'Risk' 'How to revert' 'Defend this' 'Workarounds')
types='build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test'

fail() {
  echo "::error::$1 See AGENTS.md."
  exit 1
}

# Reads from the forge, again when it fails for a reason that can pass. Returns 4 for what is not
# there.
api() {
  local try out said
  said="$(mktemp)"
  for try in 1 2 3; do
    if out="$(gh api "$@" 2>"$said")"; then
      printf '%s\n' "$out"
      return 0
    fi
    cat "$said" >&2
    if grep -Eq 'HTTP (404|410)' "$said"; then return 4; fi
    if [ "$try" != 3 ]; then sleep 5; fi
  done
  echo "The forge could not be read, so nothing was checked. Run this job again." >&2
  return 1
}

commits() {
  api --paginate "repos/$REPO/pulls/$PR/commits?per_page=100" --jq "$1"
}

conventional() {
  [[ "$1" =~ ^($types)(\([^()]+\))?!?:\ [^[:space:]] ]]
}

check_title() {
  local how="Write it as \`type(scope): subject\`, the type one of ${types//|/, }. A revert is \`revert: <what it undoes>\`."
  conventional "$title" || fail "The change request's title is not a Conventional Commit: '$title'. $how"
  local titles commit
  # A merge commit's title is the tool's. The check for one commit is what refuses it.
  titles="$(commits '.[] | select((.parents | length) < 2) | .commit.message | split("\n")[0] | gsub("[[:cntrl:]]"; "")')"
  while IFS= read -r commit; do
    [ -n "$commit" ] || continue
    conventional "$commit" || fail "A commit's title is not a Conventional Commit: '$commit'. $how Change it with \`git commit --amend\`, then \`git push --force-with-lease\`."
    if [ "$count" = 1 ] && [ "$commit" != "$title" ]; then
      fail "The commit's title and the change request's differ: '$commit' and '$title'. Make them the same: amend the commit, or edit the change request's title."
    fi
  done <<<"$titles"
  echo "Conventional Commit: $title"
}

check_issue() {
  local keyword='(close[sd]?|fix(es|ed)?|resolve[sd]?):? +#[0-9]+'
  local bodies numbers number kind status
  bodies="$(commits '.[] | .commit.message | gsub("\r"; "") | split("\n")[1:] | join("\n")')"
  numbers="$(grep -Ei "^$keyword([^[:alnum:]_]|\$)" <<<"$bodies" | grep -Eiow "$keyword" | grep -Eo '[0-9]+$' | sort -un)" || true
  [ -n "$numbers" ] || fail "No commit has a line in its body that closes an issue, such as 'Closes #12'. Add it with \`git commit --amend\`, then \`git push --force-with-lease\`. With no issue for the work, open one first."
  while IFS= read -r number; do
    status=0
    kind="$(api "repos/$REPO/issues/$number" --jq 'if .pull_request then "change request" else "issue" end')" || status=$?
    case "$status" in
      0) ;;
      4) fail "The commit closes #$number, which does not exist. Name an issue of this repository." ;;
      *) exit 1 ;;
    esac
    [ "$kind" = issue ] || fail "The commit closes #$number, which is a $kind. Name an issue of this repository."
    echo "Closes #$number"
  done <<<"$numbers"
}

check_one_commit() {
  [ "$count" = 1 ] || fail "The change request holds $count commits, and a change is exactly one. Rebase onto its base branch and squash: \`git rebase -i origin/$base\`, then \`git push --force-with-lease\`. A merge commit, such as the one from the 'Update branch' button, counts too. One stacked on another change request has that one's branch as its base, and is rebased once that one has merged."
  echo "One commit"
}

# Reads the page the forge makes of the description, not its Markdown, so that a heading in a block of
# output or in a comment is no section. Prints each heading and whether what is under it is `filled`,
# `empty` or only `none`. The line that closes an issue and an agent's signature fill nothing.
described='
  def trimmed: gsub("^\\s+|\\s+$"; "");
  def text: gsub("<[^>]*>"; "") | trimmed;
  .body_html // "" | gsub("<(img|video)\\b[^>]*>"; "image") | split("<h2")[1:][] | split("</h2>")
  | ("<h2" + .[0] | text) as $heading
  | (.[1:] | join("") | (split("<h1")[0] // "") | gsub("<h[3-6][^>]*>.*?</h[3-6]>"; "") | text | split("\n")
    | map(trimmed | select(. != "" and (test("^(🤖 Generated|(close[sd]?|fix(es|ed)?|resolve[sd]?):? #[0-9]+[.]?$)"; "i") | not)))
    | join(" ")) as $said
  | [$heading, if $said == "" then "empty" elif ($said | test("^\\W*(none|nothing|n/a)\\W*$"; "i")) then "none" else "filled" end]
  | @tsv'

check_description() {
  local found section how='`.github/pull_request_template.md` says what each section holds.'
  found="$(api -H 'Accept: application/vnd.github.html+json' "repos/$REPO/pulls/$PR" --jq "$described")"
  for section in "${sections[@]}"; do
    case "$(awk -F '\t' -v name="$section" '$1 == name { print $2; exit }' <<<"$found")" in
      filled) ;;
      empty) fail "The section \`## $section\` of the description is empty. $how" ;;
      none)
        case "$section" in
          'Defend this' | 'Workarounds') ;;
          *) fail "The section \`## $section\` of the description says only that there is none. $how" ;;
        esac
        ;;
      *) fail "The description has no section \`## $section\`. $how" ;;
    esac
  done
  echo "Every section of the description is filled in"
}

case "${1-}" in
  title | issue | one-commit | description) ;;
  *)
    echo "usage: $0 title|issue|one-commit|description" >&2
    exit 2
    ;;
esac

case "${EVENT:-pull_request}" in
  pull_request) ;;
  merge_group)
    # What the queue merges has no title of its own, and its commits are those of change requests
    # that each passed this check, which the branch rule requires before one enters the queue.
    echo "Nothing to check in the merge queue: '$1' was proven on each change request before it entered."
    exit 0
    ;;
  *)
    echo "::error::This check runs on pull_request and merge_group, not on ${EVENT}."
    exit 1
    ;;
esac

# With no control characters a title is one line, so it cannot start a command to the runner.
pr="$(api "repos/$REPO/pulls/$PR" --jq '[.title, .head.repo.full_name // "", .head.ref, .base.repo.full_name, .base.ref, (.commits | tostring)] | .[] | gsub("[[:cntrl:]]"; "")')"
{
  IFS= read -r title
  IFS= read -r head_repo
  IFS= read -r head
  IFS= read -r base_repo
  IFS= read -r base
  IFS= read -r count
} <<<"$pr"

# The changes a release makes close no issue and have titles of their own. They are known by their
# branches, and only in this repository itself, where nobody without write access can make one: a
# fork can name its branch anything. A label, one click away, would not do.
if [ "$head_repo" = "$base_repo" ]; then
  case "$head" in
    release-please--* | ns-pin--v*)
      echo "Exempt: $head is a release's own change."
      exit 0
      ;;
  esac
fi

case "$1" in
  title) check_title ;;
  issue) check_issue ;;
  one-commit) check_one_commit ;;
  description) check_description ;;
esac
