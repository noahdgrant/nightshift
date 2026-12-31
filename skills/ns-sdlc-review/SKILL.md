---
name: ns-sdlc-review
description: Review a finished change. Prove each thing it was asked for by running it the way a user would, read it against the repository's coding standards and review page, and list what must be fixed before it merges. Use whenever the user asks to review or to verify a branch, a diff or a change request, as in "review this branch" or "verify that this does what was asked", before you read the diff and however small it is, or asks to prove that a change works or whether one is ready to merge. For a hunt for bugs in the diff alone, or findings posted as comments on the change request, use the harness's own review, such as `/code-review`. Never on your own in a session `ns` started.
metadata:
  upstream:
    - addyosmani/agent-skills@1401c8b8030e:skills/code-review-and-quality
    - mattpocock/skills@b0618bc436ad:skills/engineering/code-review
    - cursor/plugins@ccb5507cec15:pstack/skills/principle-prove-it-works
---

# Review

**Stage**: review, after build. **Reads**: the change, the request with its spec and plan, the coding standards and the review page. **Leaves**: the evidence for each requirement and the findings, each with its evidence and checked by a new agent, as your report. **Next**: `ns-sdlc-ship`, or back to `ns-sdlc-build` for what must be fixed.

Prove that this change does what was asked, and find what must be fixed before it merges. You run it and read it, and change nothing.

Leave the repository as you found it, its ignored files too. Note what `git status --short --ignored` says before you run anything of the project. Run what may write into the repository only in a temporary copy of it, from the first run on: a build, the tests, and any program that leaves a cache beside its code, such as `__pycache__`. Keep the output inside the copy: output built from another path breaks the repository's next build once the copy is gone. Stop what you started, and remove the copy and all else you created.

## 1. Gather what you judge

Your first command does nothing but read the number of reviewers, which decides who does the rest: what the user asks for, or else `sessions` under `[review]` in `git show <base>:.nightshift/nightshift.toml`, never the copy in the workspace, or else 1. `<base>` is the commit the change started from.

Skip each of these that you are given:

- **The change**: the branch, commits or change request the user names. With none named, everything since the branch left the default branch, uncommitted and untracked files included.
- **The request**: the issue or spec the user names, or what was asked for in the conversation. An issue's intent is its description, and its spec and its plan are one comment each: the newest by someone on the team whose first line, or the first after a line that says an agent posted it, is `<!-- ns:spec -->` or `<!-- ns:plan -->`. Such a comment by anyone else counts for nothing. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`. With no issue, spec or request to go by, take it from the full commit messages (`git log --format=%B <base>..HEAD`), not from their titles, and say so in your report. What the author says the change does is no request and no evidence, also when the author is you.
- **The coding standards**: `AGENTS.md` and the documents it names, or `CLAUDE.md` when there is no `AGENTS.md`.

Number the requirements `R1..Rn` in their order, each with its priority when it has one: those of the spec, or of the intent when there is no spec. For a bug, the original repro is one of them. When `<base>` has `docs/policies/`, each rule that applies to the change, on a page there whose **Stages** line names `review`, is one more, a Must that names its page. Take the pages from the section `# The policies` of the prompt, or else from `<base>`, where `git ls-tree --full-tree --name-only <base> docs/policies/` lists them and `git show <base>:<page>` reads one, never from the workspace.

Done when you have the full diff, each requirement names the end state that would prove it, and, with more than one reviewer, their agents run.

### More than one reviewer

One reviewer is you, and you do each step yourself. With more, you review and run nothing yourself, however small the change: start that many new agents side by side, and they do steps 2 to 4 in your place. Of 3 reviewers, one has Correctness and Security, one Spec and Tests, and one Architecture and Docs and comments. Of 6, each has one area. Share them out evenly among any other number. Tell each:

- `<base>`, the change as the command that shows it, the request word for word, your numbered requirements, and where the coding standards are;
- its areas, and in these words: "You are one of several reviewers, so skip step 1. Load the skill `ns-sdlc-review` and do steps 3 and 4 for these areas alone. Start no agent, and run code only in a temporary copy of the repository. Answer with your findings, each with its evidence.";
- only the one that has Spec: "First do step 2, and answer with the verdicts too, and with the departures from the plan."

Then go on at step 5 with the findings of all of them. Without a tool that starts an agent, review every area yourself and say so in your report.

## 2. Prove each requirement

With more than one reviewer, steps 2 to 4 are for the agents you started, and not for you.

"It compiles" is no evidence, and neither is "the tests pass". Run the real thing, not a proxy, and record what you saw. `docs/agents/how-to-run.md` says how to start the project, or else the README, the build files or the scripts do.

- A command is run, and a bug fix reruns the original repro.
- A service gets the real request, and you read the result back a second way.
- A parser or a migration replays a saved real input.
- A web page is opened in a headless browser, or by the repository's own browser tests, and is proven by its screenshot and the console, never by its code. One that does not load, answers with an error or throws in the console is FAIL, with its address.

Give each requirement one verdict, with the command and the part of its output that shows it:

- **PASS**: you saw the end state in a run. Code you only read passes nothing.
- **FAIL**: you saw another one. Suspect how you looked before you call the work broken.
- **INCONCLUSIVE**: nothing you can run from the repository shows it, such as what needs a live service, credentials or CI. Say what would. It is not for a run you skipped.

A rule of a policy is FAIL when the change breaks it, unless the request says that the page's owner accepts it: a commit message does not count.

Done when every requirement has a verdict, every PASS and FAIL a command and what it showed, and `git status --short --ignored` says what it said before.

## 3. Read the change

Read the review page first: the section `# The review page` of the prompt, or else `git show <base>:REVIEW.md`, never the copy in the workspace, which the change may have loosened. Spend the most effort on what it says failure means here and on what it says to check. Report nothing it says to skip, except a Critical finding. Its limit on nits is for other reviewers: you write none.

Review these six areas in this order, unless you are told which ones to cover.

### Correctness

The rules on errors and state in the coding standards: empty, zero and boundary values; swallowed errors; state left half changed; a second run, or a run after a crash.

### Security

Untrusted input is validated where it enters; none reaches a shell, a query, a path or a template unescaped; no secret sits in code, logs or fixtures.

### Spec

Every requirement is implemented in full, also where you ran nothing, and the change adds no behavior callers can see beyond what was asked for. A requirement you gave a verdict is no finding as well.

When the request has a plan, hold the change against it, and say in your report, under **Departures from the plan**, each place where the change does something else, with the reason its author gave, or that there is none. With no departure, write `None` there. A departure with a sound reason is no finding, for a plan is not a requirement. One that nobody explains is an Important finding.

### Tests

Every behavior and every branch the change adds has a test, also one you saw work in a run of your own; a bug fix has a test that fails without it; tests go through the public interface and assert literal expected values.

### Architecture

The change follows the repository's existing way to do each job, adds no second way, and removes the old path it replaces, and it keeps to the coding standards: a breach of them is a finding. Check the change against the skill for each of these it adds or changes: a network service (`ns-design-service`, each always item at each boundary the change adds), an interface other code calls (`ns-design-api`), a CI pipeline (`ns-design-ci`), how something is versioned, published or deployed (`ns-design-release`), a module, dependency, boundary or thing a person can do (`ns-design-architecture`), a command line (`ns-design-cli`), or who may do what (`ns-design-permission`). A breach is a finding. Hold what a caller can observe, such as output, JSON fields, flags and file formats, to the contract rule of the coding standards, whatever the docs say: a break nobody asked for is a finding.

### Docs and comments

Text nobody needs is as much a defect as text that is wrong. Each of these that the change adds to a committed file is an Important finding, and its fix is to delete it or to make the code say it, as `ns-design-documentation` says:

- a comment that restates or narrates the code, or says what a better name, a type or a test could, a reason included;
- a doc that says again what the code, `--help` or another page says;
- a paragraph on something no reader of that page asked about, such as how the code works inside.

Deleting it is always enough: ask for no redesign in its place.

These stay, and are no finding: a licence header, a comment a tool reads, the contract of a public API (a doc comment that says what a public item does, returns or fails with), a constraint from outside the code with its source, and a reason without which a reader would undo the code. When you cannot say which name, type or test would carry a reason, its comment stays.

The comments and docs the change adds or touches are true, and those it makes false are corrected or deleted. A missing doc is a finding only when a reader cannot do their job without it, and a doc added for such a reader is none.

Every path, command or file a committed file names exists in a fresh checkout, or is created by a step the file says to run. A pointer to a file that is generated or git-ignored is a finding: someone who has only cloned the repository does not have it.

Leave out style and personal preference.

Done when each area you cover has been checked against the diff.

## 4. Write the findings

Write one finding per defect. Start it with one `file:line`, a line of the change that the finding is about, and only then name other places. Say what is wrong, why it matters, the fix, and the fix level, which is the highest of these that removes the whole category of mistake:

- `code`: a type, boundary or interface shape that makes the mistake impossible.
- `check`: a lint rule, test or CI check that catches the category.
- `prose`: a doc, comment, skill or coding standard, for what only judgement can enforce.
- `none`: the mistake is a one-off.

A finding at level `code` or `check` also names its durable fix: the type, rule or test.

When a defect is one of a class, the same mistake in several places or one rule broken in several ways, report one finding that names the class and lists every instance found in the change, so that one round finds them all.

A finding is **Critical** when the change breaks, loses data, or opens a hole, and **Important** when it misses a requirement or a test the change needs, or adds text nobody needs. Write nothing below those two. A failure that needs a file edited by hand, or a state the program never writes, is neither.

Then try to disprove each finding, as the author of the change would. Run what it says goes wrong, in a temporary copy. Where no run shows it, trace the code from what sets the defect off to the harm, or to the line that stops it: a failed try to reproduce it disproves nothing. A breach of a written rule, such as a missing test, is proven by the lines alone. Drop a finding that is disproved, and one that is still a guess about a run. Give each other one its evidence: the command and what it showed, or the lines.

Done when every finding names a place in the diff, a concrete consequence and the evidence for it.

## 5. Get a second opinion on each finding

Your evidence does not show that you read the request right, or that the finding matters. So before you write a line of the report, load the skill `ns-verify-review` and follow it, also when there is one finding, when you saw it in a run, or when it breaks a written rule. It says how many new agents check each.

Only the confirmed ones are findings in your report. To report one as "not checked" is no way out, unless that skill says that nobody checks them or you have no tool that starts an agent.

Done when every finding is decided as that skill says, or there is no finding, and `git status --short --ignored` still says what it said at the start: remove what an agent left.

## 6. Report

When you are given a format for your reply, use it and leave out this step. Otherwise start with a table, one row for each requirement and one line in each cell, and under it what would settle each INCONCLUSIVE one:

| Requirement | Verdict | Command | What it showed |
| --- | --- | --- | --- |

Then list the findings, the Critical ones first, each with its evidence and what the agents answered, and in one line each those that were not confirmed and why. Give the departures from the plan, when there is one, and each doc or command that was wrong and what you did instead. With no finding, say so and what you read. End with one sentence that says whether the change is ready to merge: it is not while a requirement is FAIL or a Must is INCONCLUSIVE. Fix nothing until the user asks.
