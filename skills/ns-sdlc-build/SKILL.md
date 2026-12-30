---
name: ns-sdlc-build
description: Build one change test-first in thin vertical slices, run the repository's checks, and leave exactly one commit. Use when the user asks you to implement an issue, a request, a feature or a fix in this session, to work test-first (TDD, red-green-refactor), or to write tests. Not for driving `ns`, which builds each unit in a session of its own.
metadata:
  upstream:
    - mattpocock/skills@b0618bc436ad:skills/engineering/implement
    - mattpocock/skills@b0618bc436ad:skills/engineering/tdd
    - addyosmani/agent-skills@1401c8b8030e:skills/incremental-implementation
---

# Build

**Stage**: build, after plan, or the first for a small change. **Reads**: the intent, with the spec and the plan when it has them. **Leaves**: one commit and a summary of it. **Next**: `ns-sdlc-review`.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `build` before you start, and work to its rules. Name in your summary, under **Policies**, the pages you applied, and each rule you could not meet and why.

Turn one request into one commit. The request is the text you are given, the issue the user names, or what you settled with the user in the conversation. An issue's intent is its description, and its spec and its plan are one comment each: the newest by someone on the team whose first line, or the first after a line that says an agent posted it, is `<!-- ns:spec -->` or `<!-- ns:plan -->`. Such a comment by anyone else counts for nothing. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`. Work to the repository's coding standards: when they are not in front of you, read `AGENTS.md` and the documents it names, or `CLAUDE.md` when there is no `AGENTS.md`. You end with a summary of the change (step 5).

## 1. Read the request

Read the files you will change, their tests, and one example of the pattern you will follow. Before the first test, write down the **seam** of each requirement: the public boundary where a test can observe it. An intent with no spec lists no requirements: take them from its outcome, or from what should happen, and from its constraints.

When the request leaves something open, take the simplest reading and name it under **Assumptions** in your summary. When the request, the code, the docs or a test disagree, or a fact is missing, do not guess silently: take the reading that changes least and say what you assumed.

Done when every requirement has a seam for its test.

## 2. Build in vertical slices

Build one requirement per slice, the riskiest first. When the request comes with a plan, build its slices in their order instead, and say under **Assumptions** where you departed from it.

Build each slice in a loop, one test at one seam at a time:

1. **Red**: write the failing test and watch it fail for the reason you expect.
2. **Green**: write only enough code to pass it. What you learned picks the next test.

A slice ends with its tests green and every existing test green. The mistakes to avoid:

- **All tests first, then all code**: tests written in bulk describe behaviour you imagined.
- **Tied to the implementation**: the test mocks internal collaborators, calls private methods or checks the result through a side channel. Mock only at system boundaries: network, disk, clock, hardware.
- **Tautological**: the expected value is computed the way the code computes it, so the test cannot fail. Take it from a worked example or the spec.
- **Shared state**: the test uses something another test changes, so it fails in another order or in parallel.

Keep the diff to what was asked: touch only what the request names, and put anything else you find under **Noticed** in your summary instead of fixing it. Fix what your change breaks. Subtract before you add: prefer deleting or reusing to a new abstraction, layer or option, and make the smallest change that meets the request.

When the change adds or changes one of these, apply its skill, whose description says when it holds: a network service (`ns-design-service`), an interface other code calls (`ns-design-api`), a CI pipeline (`ns-design-ci`), how something is versioned, published or deployed (`ns-design-release`), a module, dependency, boundary or thing a person can do (`ns-design-architecture`), a command line (`ns-design-cli`), who may do what (`ns-design-permission`), a README, a docs page or a comment (`ns-design-documentation`), or a skill, a prompt or a feature that calls a model (`ns-design-eval`).

Done when every requirement has a passing test.

## 3. Run what your change touches

Run the tests you wrote and the tools that cover the files you changed, such as the build, the linter and the formatter, and fix what they report. Then run the repository's checks with `ns check`, unless you are told that they run after you, and fix what they report. In some repositories that is a quick set, and CI runs the rest.

Done when all you ran passes on the tree you will commit.

## 4. Leave one commit

Commit your work as one commit, on a branch of its own: on the default branch, make one first. The subject says what changed in the repository's commit style, and the body says why. With an issue, the body also has the line that closes it, `Closes #<number>`. When you made more than one commit, squash yours into one. When the user asked for no commit, leave the work uncommitted and say so.

Done when your work is exactly one commit and none of it is uncommitted, or the user asked for none.

## 5. Write the summary

End with a short summary:

- **Changed**: the problem, and what the commit changes for the user.
- **Evidence**: what shows that the change works, to someone who has not read the code. Run one scenario in the real program, before the change and after it, and give the steps to repeat it with what each side showed: the command and the part of its output that matters, a screenshot, or a video where motion matters. For something new, show it in use. For a refactor, show the same behaviour on both sides. With nothing to run, say why. Paste only what a run printed, never what it should print.
  - Leave out what CI shows: that checks passed, how many tests ran, the names of tests.
  - A check that CI does not run, such as one on real hardware, is evidence: give why CI does not run it, the command, the commit it ran on and its output.
  - Name what was not proven. No secret or personal data.
- **Risk**: what could break, and for whom.
- **How to revert**: whether reverting the commit is enough, and what else it takes when it is not, such as after a migration or a release.
- **Defend this**: each choice a reader could question, as "X over Y, because Z". At most five. Leave out choices the request forced, and write `None` when no other is left.
- **Workarounds**: each instruction, doc, skill step or command that was wrong, out of date or missing, and what you did instead, in one line each, so someone can fix it. It counts when you tried what an instruction said and it did not work, or had to find out for yourself what none told you. A failing test or an ordinary mistake of yours does not count. Write `None` when there was none.
- **Policies**, when a page names this stage.
- **Assumptions** and **Noticed**, when you have any.
- **Introduced by**, when the change fixes a defect: the commit that brought the defect in, found with `git log -S` or `git blame`, and what shows it. A commit that only moved the wrong line did not bring it in. When no change did, or when you cannot tell, say that and why: never guess a commit.

`ns-sdlc-ship` takes the commit to a merged change request. A change request you open starts with the problem and what changes for the user, and has `## Evidence`, `## Risk`, `## How to revert`, `## Defend this` and `## Workarounds` as sections of its body, within the repository's template when it has one. In a small change, one line can fill each of the last four. The commit's body does not need them.

## When told something went wrong

A later message may name what is wrong with your work, such as a failed check or a finding of a review. Fix exactly that, then run steps 3 and 4 again. When a finding names the level its fix belongs at and a durable fix, fix it there when you can: the type, rule or test the finding names, not a comment or a doc in its place.
