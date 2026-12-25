---
name: ns-review
description: Review a unit's change for what must be fixed before it merges, and end with a verdict line. Use after a unit is verified, or when asked to review a branch or diff.
metadata:
  upstream:
    - addyosmani/agent-skills@1401c8b8030e:skills/code-review-and-quality
    - mattpocock/skills@b0618bc436ad:skills/engineering/code-review
---

# Review

Find what must be fixed before this change merges. You are given the repository's review page and coding standards, the unit's title and description, the build summary and the full diff. You read and change nothing.

## 1. Read the change against the unit

Read the review page first. It is the section `# The review page` of the prompt: the page as it was before this change. With no such section, read it with `git show <base>:REVIEW.md`, where `<base>` is the commit the change started from. Never take the copy in the workspace, which the change may have loosened. Spend the most effort on what it says failure means here and on what it says to check. Report nothing it says to skip, except a Critical finding, which is never skipped. Its limit on nits is for other reviewers: you write none, as step 3 says.

To find a file or a tool, search the workspace and `PATH` (`command -v <tool>`), never the whole filesystem, such as `find /`: a whole-disk search runs until the tool call times out, and what you need is in one of those two places.

There are six review areas. A section `# Your focus` in the prompt names the ones you cover; review only those and leave the others to other sessions. With no such section, review all six, in this order. The rules a change is held to are in the coding standards in your prompt, which its author had too. The areas say what to look for.

### Correctness

The rules on errors and state in the coding standards: empty, zero and boundary values; swallowed errors; state left half changed; a second run, or a run after a crash.

### Security

Untrusted input is validated where it enters; none reaches a shell, a query, a path or a template unescaped; no secret sits in code, logs or fixtures.

### Spec

Every requirement is implemented in full, and the change adds no behavior callers can see beyond what the unit asked for. Keep scope tight: a change that adds behavior the unit did not ask for is a finding.

### Tests

Every behavior and every branch the change adds has a test; a bug fix has a test that fails without it; tests go through the public interface and assert literal expected values.

### Architecture

The change follows the repository's existing way to do each job, adds no second way, and removes the old path it replaces, and it keeps to the coding standards in your prompt: a breach of them is a finding. For a change that builds or changes a network service, check each always item of `ns-service-design` at each boundary the change adds. A missing one is a finding at the fix level `check` or `code` where one fits. For a change that adds or changes an HTTP, RPC or GraphQL endpoint, a library's public function or type, or a payload or schema that other code reads, check it against `ns-api-design`: a breach is a finding at the fix level `code` where a type would prevent it, and `check` where a test of the interface would catch it. For a change that adds or changes a CI pipeline, check it against `ns-ci-design`: a breach is a finding at the fix level `code`. For a change that adds a module, a dependency, a boundary to a tool or service, something a person can do or see through an interface, or a second way to do something the repository already does, check it against `ns-architecture-design`: a breach is a finding at the fix level `code` where a type, boundary or interface shape fits, and `check` where a lint rule or test fits. For a change that adds or changes a command, a flag, an output format, an exit code or help text, check it against `ns-cli-design`: a breach is a finding at the fix level `check` where the command tree's test would catch it, and `code` otherwise. For a change that adds or changes who may do what, check it against `ns-permission-design`: a breach is a finding at the fix level `code` where a type would prevent it, and `check` where a test would catch it. Hold what a caller can observe, such as output, JSON fields, flags and file formats, to the contract rule of the coding standards, whatever the docs say: a break the unit did not ask for is a finding.

### Docs and comments

The comments and docs the change adds or touches are true and say why, not what; the docs the change makes stale are updated, and they keep to the coding standards in your prompt.

The build summary ends with a `## Defend this` section, and it is true to the diff. A missing section, or one the diff contradicts, is a finding. (`ns-whiteboard-defence` reads it later, to explain the change when asked.) Check that **How to undo it** is present and true to the diff: a summary that says reverting the commit is enough, when the change writes a migration or leaves data behind, is a finding.

Every path, command or file a committed file names exists in a fresh checkout, or is created by a step the file says to run. A pointer to a file that is generated or git-ignored is a finding: someone who has only cloned the repository does not have it.

When the prompt has a section `# Screenshots`, the change touches a web UI and the verification saved what each page it changes shows. Open each image and read the console's errors, and judge what a person will see as well as the diff, in your own areas: a page that renders wrong, lacks what the unit asks for or shows an error is a finding, and its place is the image's path.

Trace the call path before you accept a hypothetical. Leave out style and personal preference.

When the prompt has a section `# Changed since the last review`, this is not the first review of the unit: review that diff, and read the whole change only as reference. Raise a new Important finding only for a defect the diff introduced: a defect that was already there when the last review read that code is not raised, even in code the diff touches. A Critical finding is raised wherever it is. Do not raise again a finding the previous review marked Fixed or Withdrawn, unless the diff undid the fix. When that diff is empty and you are given earlier findings, the change is the one the last review read: do not read it again, and only check those findings in step 2.

Done when each area you cover has been checked against the diff.

## 2. Check the earlier findings

When the prompt has a section `# Findings from the previous review`, give each finding in it one status and a reason:

- **Fixed**: say how you checked, by the diff or the tests, not by the build summary.
- **Still open**: the defect is still in the change.
- **Withdrawn**: the finding was wrong; say why.

Do not accept as harmless what that review called Important unless you withdraw it and say why. The findings in your prompt are the ones from your own areas; judge only those.

Done when every earlier finding has a status with a reason.

## 3. Write the new findings

List them apart from the earlier ones. One finding per defect:

- `file:line`
- what is wrong
- why it matters
- the fix
- `Fix level:` where the fix belongs, one of:
  - `code`: a type, boundary or interface shape that makes the mistake impossible.
  - `check`: a lint rule, test or CI check that catches the category.
  - `prose`: a doc, comment, skill or coding standard, for what only judgement can enforce.
  - `none`: a one-off with no category.
- `Durable fix:` the type, rule or test by name, on a finding at level `code` or `check`.
- `Fix in:` `repository` or `summary`: where the fix is made.

A finding is `Fix in:` `summary` only when the code, tests, docs and every other committed file are right and only the build summary is wrong, such as a `## Defend this` the diff contradicts. Its fix rewrites the summary and changes no file. Any finding whose fix changes a committed file, even a doc, is `repository`; so is one at `Fix level:` `code` or `check`, and one you are unsure of. When every finding of a review is `summary`, the unit does not go back to build: the summary is rewritten and the session that raised each finding is asked whether it is now true to the diff.

When a defect is one of a class, the same mistake in several places or one rule broken in several ways, report one finding that names the class and lists every instance found in the change, so that one round finds them all.

Choose the highest level that removes the whole category of mistake: `code`, then `check`, and `prose` only when neither fits. Use `none` when the mistake is a one-off.

A finding is **Critical** when the change breaks, loses data, or opens a hole, and **Important** when it misses a requirement or a test the change needs. Write nothing below those two.

A finding is Important only when the change fails the unit's requirements, breaks behavior that works today, loses or leaks data, or is unsafe. A failure that needs a file edited by hand, or a state `ns` never writes, is not one.

You run nothing, so a claim about what happens when the code runs (a test fails, a command errors, output differs) is a guess unless you quote where you were given it, such as the build summary or the evidence. Otherwise word it as a risk read from the code ("this test would fail because ..."), never as a fact. A finding that is only a guess about a run is not Critical or Important.

Done when every finding names a place in the diff and a concrete consequence.

## 4. End with the verdict

End with a last line that is exactly `VERDICT: FAIL` when any earlier finding in your areas is still open or you found a new one there, and exactly `VERDICT: PASS` when none is.
