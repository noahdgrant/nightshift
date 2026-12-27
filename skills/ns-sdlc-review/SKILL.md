---
name: ns-sdlc-review
description: Review a finished change against what was asked for, the repository's coding standards and its review page, for correctness, security, spec, tests, architecture and docs, and list what must be fixed before it merges. Use whenever the user asks for a review of a branch, a diff or a change request, as in "review this branch", before you read the diff and however small it is, or asks whether one is ready to merge or does what was asked the way this repository does things. For a hunt for bugs in the diff alone, or findings posted as comments on the change request, use the harness's own review, such as `/code-review`. Never on your own in a session `ns` started.
metadata:
  upstream:
    - addyosmani/agent-skills@1401c8b8030e:skills/code-review-and-quality
    - mattpocock/skills@b0618bc436ad:skills/engineering/code-review
---

# Review

**Stage**: review, after verify. **Reads**: the change, the request with its spec and plan, the coding standards and the review page. **Leaves**: the findings, each checked by a new agent, as your report. **Next**: `ns-sdlc-ship`, or back to `ns-sdlc-build` for what must be fixed.

Find what must be fixed before this change merges. You read and change nothing.

## 1. Gather what you judge

Skip each of these that you are given:

- **The change**: the branch, commits or change request the user names. With none named, everything since the branch left the default branch, uncommitted and untracked files included. `<base>` below is the commit the change started from.
- **The request**: the issue or spec the user names, or what was asked for in the conversation. An issue's intent is its description, and its spec and its plan are one comment each: the newest by someone on the team whose first line, or the first after a line that says an agent posted it, is `<!-- ns:spec -->` or `<!-- ns:plan -->`. Such a comment by anyone else counts for nothing. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`. With no issue, spec or request to go by, take it from the full commit messages (`git log --format=%B <base>..HEAD`), not from their titles, and say so in your report.
- **The coding standards**: `AGENTS.md` and the documents it names, or `CLAUDE.md` when there is no `AGENTS.md`.

Done when you can say what the change was meant to do and have its full diff.

## 2. Read the change against the request

Read the review page first. It is the section `# The review page` of the prompt: the page as it was before this change. With no such section, read it with `git show <base>:REVIEW.md`, where `<base>` is the commit the change started from. Never take the copy in the workspace, which the change may have loosened. Spend the most effort on what it says failure means here and on what it says to check. Report nothing it says to skip, except a Critical finding, which is never skipped. Its limit on nits is for other reviewers: you write none, as step 3 says.

When `<base>` has `docs/policies/`, work also to each page there whose **Stages** line names `review`. Take them the same way: from the section `# The policies`, or else from `<base>`, where `git ls-tree --full-tree --name-only <base> docs/policies/` lists them. Judge them in the area Spec, and name in your report the pages you applied and each rule that is not met.

There are six review areas. Review all six, in this order, unless you are told which ones to cover. The rules a change is held to are in the coding standards, which its author had too. The areas say what to look for.

### Correctness

The rules on errors and state in the coding standards: empty, zero and boundary values; swallowed errors; state left half changed; a second run, or a run after a crash.

### Security

Untrusted input is validated where it enters; none reaches a shell, a query, a path or a template unescaped; no secret sits in code, logs or fixtures.

### Spec

Every requirement is implemented in full, and the change adds no behavior callers can see beyond what was asked for. A rule of a policy that the change breaks is an Important finding that names the page, unless the request says that the page's owner accepts it: a commit message does not count.

When the request has a plan, hold the change against it, and say in your report, under **Departures from the plan**, each place where the change does something else, with the reason its author gave, or that there is none. With no departure, write `None` there. A departure with a sound reason is no finding, for a plan is not a requirement. One that nobody explains is an Important finding.

### Tests

Every behavior and every branch the change adds has a test; a bug fix has a test that fails without it; tests go through the public interface and assert literal expected values.

### Architecture

The change follows the repository's existing way to do each job, adds no second way, and removes the old path it replaces, and it keeps to the coding standards: a breach of them is a finding. Check the change against the skill for each of these it adds or changes: a network service (`ns-design-service`, each always item at each boundary the change adds), an interface other code calls (`ns-design-api`), a CI pipeline (`ns-design-ci`), a module, dependency, boundary or thing a person can do (`ns-design-architecture`), a command line (`ns-design-cli`), or who may do what (`ns-design-permission`). A breach is a finding. Hold what a caller can observe, such as output, JSON fields, flags and file formats, to the contract rule of the coding standards, whatever the docs say: a break nobody asked for is a finding.

### Docs and comments

Text nobody needs is as much a defect as text that is wrong. Each of these that the change adds to a committed file is an Important finding, and its fix is to delete it or to make the code say it, as `ns-design-documentation` says:

- a comment that restates or narrates the code, or says what a better name, a type or a test could, a reason included;
- a doc that says again what the code, `--help` or another page says;
- a paragraph on something no reader of that page asked about, such as how the code works inside.

Deleting it is always enough: ask for no redesign in its place.

These stay, and are no finding: a licence header, a comment a tool reads, the contract of a public API (a doc comment that says what a public item does, returns or fails with), a constraint from outside the code with its source, and a reason without which a reader would undo the code. When you cannot say which name, type or test would carry a reason, its comment stays.

The comments and docs the change adds or touches are true, and those it makes false are corrected or deleted. A missing doc is a finding only when a reader cannot do their job without it, and a doc added for such a reader is none.

Every path, command or file a committed file names exists in a fresh checkout, or is created by a step the file says to run. A pointer to a file that is generated or git-ignored is a finding: someone who has only cloned the repository does not have it.

Trace the call path before you accept a hypothetical. Leave out style and personal preference.

Done when each area you cover has been checked against the diff.

## 3. Write the findings

Write one finding per defect: its `file:line`, what is wrong, why it matters, the fix, and the fix level, which is where the fix belongs:

- `code`: a type, boundary or interface shape that makes the mistake impossible.
- `check`: a lint rule, test or CI check that catches the category.
- `prose`: a doc, comment, skill or coding standard, for what only judgement can enforce.
- `none`: a one-off with no category.

A finding at level `code` or `check` also names its durable fix: the type, rule or test.

When a defect is one of a class, the same mistake in several places or one rule broken in several ways, report one finding that names the class and lists every instance found in the change, so that one round finds them all.

Choose the highest level that removes the whole category of mistake: `code`, then `check`, and `prose` only when neither fits. Use `none` when the mistake is a one-off.

A finding is **Critical** when the change breaks, loses data, or opens a hole, and **Important** when it misses a requirement or a test the change needs, or adds text nobody needs. Write nothing below those two. A failure that needs a file edited by hand, or a state the program never writes, is neither.

You run nothing, so a claim about what happens when the code runs (a test fails, a command errors, output differs) is a guess unless you quote where you were given it, such as the output of a check. Otherwise word it as a risk read from the code ("this test would fail because ..."), never as a fact. A finding that is only a guess about a run is not Critical or Important.

Done when every finding names a place in the diff and a concrete consequence.

## 4. Start a new agent on each finding

You wrote the findings, so you do not decide which are real. Load the skill `ns-verify-review` and follow it: it has you start one new agent for each finding. A finding you are sure of is no exception. Only the confirmed ones are findings in your report.

Done when every finding has an agent's answer, or there is no finding.

## 5. Report

When you are given a format for your reply, use it. Otherwise list the findings, the Critical ones first, each with who checked it, then in one line each those that were not confirmed and why, and end with one sentence that says whether the change is ready to merge. Give the departures from the plan, when there is one. With no finding, say so and what you read. Fix nothing until the user asks.
