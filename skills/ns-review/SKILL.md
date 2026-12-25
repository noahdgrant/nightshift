---
name: ns-review
description: Review a finished change against what was asked for, the repository's coding standards and its review page, for correctness, security, spec, tests, architecture and docs, and list what must be fixed before it merges. Use when the user asks whether a branch, a diff or a change request is ready to merge, or does what was asked the way this repository does things. For a hunt for bugs in the diff alone, or findings posted as comments on the change request, use the harness's own review, such as `/code-review`. Never on your own in a session `ns` started.
metadata:
  upstream:
    - addyosmani/agent-skills@1401c8b8030e:skills/code-review-and-quality
    - mattpocock/skills@b0618bc436ad:skills/engineering/code-review
---

# Review

Find what must be fixed before this change merges. You read and change nothing.

## 1. Gather what you judge

Skip each of these that you are given:

- **The change**: the branch, commits or change request the user names. With none named, everything since the branch left the default branch, uncommitted and untracked files included. `<base>` below is the commit the change started from.
- **The request**: the issue or spec the user names, or what was asked for in the conversation. With neither, take it from the commit messages, and say so in your report.
- **The coding standards**: `AGENTS.md` and the documents it names, or `CLAUDE.md` when there is no `AGENTS.md`.

Done when you can say what the change was meant to do and have its full diff.

## 2. Read the change against the request

Read the review page first. It is the section `# The review page` of the prompt: the page as it was before this change. With no such section, read it with `git show <base>:REVIEW.md`, where `<base>` is the commit the change started from. Never take the copy in the workspace, which the change may have loosened. Spend the most effort on what it says failure means here and on what it says to check. Report nothing it says to skip, except a Critical finding, which is never skipped. Its limit on nits is for other reviewers: you write none, as step 3 says.

To find a file or a tool, search the repository and `PATH` (`command -v <tool>`), never the whole filesystem, such as `find /`: a whole-disk search runs until the tool call times out, and what you need is in one of those two places.

There are six review areas. Review all six, in this order, unless you are told which ones to cover. The rules a change is held to are in the coding standards, which its author had too. The areas say what to look for.

### Correctness

The rules on errors and state in the coding standards: empty, zero and boundary values; swallowed errors; state left half changed; a second run, or a run after a crash.

### Security

Untrusted input is validated where it enters; none reaches a shell, a query, a path or a template unescaped; no secret sits in code, logs or fixtures.

### Spec

Every requirement is implemented in full, and the change adds no behavior callers can see beyond what was asked for. Keep scope tight: a change that adds behavior nobody asked for is a finding.

### Tests

Every behavior and every branch the change adds has a test; a bug fix has a test that fails without it; tests go through the public interface and assert literal expected values.

### Architecture

The change follows the repository's existing way to do each job, adds no second way, and removes the old path it replaces, and it keeps to the coding standards: a breach of them is a finding. For a change that builds or changes a network service, check each always item of `ns-service-design` at each boundary the change adds. A missing one is a finding at the fix level `check` or `code` where one fits. For a change that adds or changes an HTTP, RPC or GraphQL endpoint, a library's public function or type, or a payload or schema that other code reads, check it against `ns-api-design`: a breach is a finding at the fix level `code` where a type would prevent it, and `check` where a test of the interface would catch it. For a change that adds or changes a CI pipeline, check it against `ns-ci-design`: a breach is a finding at the fix level `code`. For a change that adds a module, a dependency, a boundary to a tool or service, something a person can do or see through an interface, or a second way to do something the repository already does, check it against `ns-architecture-design`: a breach is a finding at the fix level `code` where a type, boundary or interface shape fits, and `check` where a lint rule or test fits. For a change that adds or changes a command, a flag, an output format, an exit code or help text, check it against `ns-cli-design`: a breach is a finding at the fix level `check` where the command tree's test would catch it, and `code` otherwise. For a change that adds or changes who may do what, check it against `ns-permission-design`: a breach is a finding at the fix level `code` where a type would prevent it, and `check` where a test would catch it. Hold what a caller can observe, such as output, JSON fields, flags and file formats, to the contract rule of the coding standards, whatever the docs say: a break nobody asked for is a finding.

### Docs and comments

The comments and docs the change adds or touches are true and say why, not what; the docs the change makes stale are updated, and they keep to the coding standards.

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

A finding is **Critical** when the change breaks, loses data, or opens a hole, and **Important** when it misses a requirement or a test the change needs. Write nothing below those two.

A finding is Important only when the change fails the requirements, breaks behavior that works today, loses or leaks data, or is unsafe. A failure that needs a file edited by hand, or a state the program never writes, is not one.

You run nothing, so a claim about what happens when the code runs (a test fails, a command errors, output differs) is a guess unless you quote where you were given it, such as the output of a check. Otherwise word it as a risk read from the code ("this test would fail because ..."), never as a fact. A finding that is only a guess about a run is not Critical or Important.

Done when every finding names a place in the diff and a concrete consequence.

## 4. Report

When you are given a format for your reply, use it. Otherwise list the findings, the Critical ones first, and end with one sentence that says whether the change is ready to merge. With no finding, say so and what you read. Fix nothing until the user asks.
