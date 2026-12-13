---
name: ns-build
description: Build a unit. Implement it test-first in thin vertical slices, run the repository's checks, and leave exactly one commit. Use when a unit is ready to build, or when asked to implement an issue.
metadata:
  upstream:
    - mattpocock/skills@b0618bc436ad:skills/engineering/implement
    - addyosmani/agent-skills@1401c8b8030e:skills/incremental-implementation
---

# Build

Turn one unit into one commit. You are given the repository's coding standards, the unit's title and description, the commit the branch started from, and how to run the repository's checks. You end with the build summary, in a message marked as it (step 5).

## 1. Read the unit

Read the files you will change, their tests, and one example of the pattern you will follow. Map each requirement to a place a test can observe it.

To find a file or a tool, search the workspace and `PATH` (`command -v <tool>`), never the whole filesystem, such as `find /`: a whole-disk search runs until the tool call times out, and what you need is in one of those two places.

When the unit leaves something open, take the simplest reading and name it under **Assumptions** in your summary. When the unit, the code, the docs or a test disagree, or a fact is missing, do not guess silently: take the reading that changes least and say what you assumed.

Done when every requirement has a seam for its test.

## 2. Build in vertical slices

Run the test-driven loop in the instructions that follow these, one requirement per slice, the riskiest first. Each slice ends with its test green and every existing test green.

Keep the diff to what the unit asks: touch only what it names, and put anything else you find under **Noticed** in your summary instead of fixing it. Fix what your change breaks. Subtract before you add: prefer deleting or reusing to a new abstraction, layer or option, and make the smallest change that meets the unit. Test behavior, not implementation: a test goes through the public interface and asserts literal expected values.

When the unit builds or changes a network service, apply `ns-service-design`.

When the unit adds or changes an HTTP, RPC or GraphQL endpoint, a library's public function or type, or a payload or schema that other code reads, apply `ns-api-design`.

When the unit adds or changes a CI pipeline, apply `ns-ci-design`.

When the unit adds a module, a dependency, a boundary to a tool or service, something a person can do or see through an interface, or a pattern the repository has no example of, apply `ns-architecture-design`.

When the unit adds or changes a command, a flag, an output format, an exit code or help text of a command-line tool, apply `ns-cli-design`.

When the unit adds or changes who may do what, apply `ns-permission-design`.

Done when every requirement has a passing test.

## 3. Run what your change touches

Run the tests you wrote and the tools that cover the files you changed, such as the build, the linter and the formatter, and fix what they report. Do not run the repository's full checks: ns runs them after you finish and hands back to you what fails, and on a repository whose checks are slow a full run can outlast your session.

Done when the tests and tools your change touches pass on the tree you will commit.

## 4. Leave one commit

Commit all the work as one commit. The subject says what changed in the repository's commit style, and the body says why. When you made more than one commit, squash them into one.

Done when the branch holds exactly one commit past its starting commit and nothing is uncommitted.

## 5. Write the summary

End with a short summary. Start that message with a line that is exactly `<!-- ns:summary -->`: ns takes the summary from the last message that has this line, and never from an unmarked one, so a remark you make afterwards, such as on a background task that reported late, replaces nothing. When a later change makes the summary untrue, write the whole summary again, marked the same way. It holds:

- **Changed**: what the commit does.
- **Tests**: each requirement and the test that covers it.
- **Assumptions** and **Noticed**, when you have any.
- **`## Defend this`**: the section just before `## Workarounds`. Its reader is a person who may be asked to defend the change and did not read every line, so write it about the change as a whole, not about lines of code. `ns-whiteboard-defence` answers from it later. A section that restates the diff is wrong. Use plain sentences, at most 18 lines in all, covering:
  - **Decisions**: each choice a reader could question, as "X over Y, because Z". At most five. Leave out choices the unit forced.
  - **Hostile or malformed input**: what happens when an input or a caller is malicious or wrong, at each boundary the change touches. When it touches none, write `Not applicable` and say why.
  - **Where it fails**: its limits, how it fails and what it does not handle.
  - **How to undo it**: what a person does to back the change out, and what it leaves behind, such as a migration to reverse, a flag to turn off or data the change wrote. When reverting the commit is the whole answer, say so in one line.
- **Workarounds**: the section `## Workarounds`, always present. See below.

When you are given the summary of an earlier build of this unit, yours replaces it, so it still describes the unit's whole change, not only this session's work, such as resolving a rebase conflict or fixing a finding. Keep what still holds, change what your work made untrue, and add what you changed.

### Workarounds

List each instruction, doc, skill step or command that was wrong, out of date or missing, and what you did instead, so someone can fix it. A person reads this section in the change request, so keep each workaround to one line. When there was none, write the single word `None`.

It counts when you tried what an instruction said and it did not work (a command that does not exist, a wrong path, a stale doc), or when you had to find out for yourself what no instruction told you (where to run the checks, which port is free). A failing test or an ordinary code mistake of yours does not count.

## When told something went wrong

A later message names what was left wrong: uncommitted changes, extra commits (the resumed session is asked to squash them, and that costs no attempt), failed checks (handed back to the resumed session to fix, which costs no attempt either), or findings from a check of your work. Fix exactly that, then run steps 3 and 4 again. When a finding carries a `Fix level:` and a `Durable fix:`, fix it at that level when you can: the type, rule or test the finding names, not a comment or a doc in its place.
