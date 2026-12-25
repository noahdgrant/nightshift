---
name: ns-sdlc-verify
description: Prove that a finished change meets each requirement it was asked for, by running the real thing the way a user would and changing nothing, and end with a table of evidence. Use when the user asks to verify a change or to prove that it works, or before a change with several requirements is called done. Not for the tests and quick runs you do while you build, which stay part of building, and never on your own in a session `ns` started.
metadata:
  upstream:
    - cursor/plugins@ccb5507cec15:pstack/skills/principle-prove-it-works
---

# Verify

**Stage**: verify, after build. **Reads**: the requirements, in the spec or else the intent, and the change. **Leaves**: the evidence for each requirement, as your report. **Next**: `ns-sdlc-review`, or back to `ns-sdlc-build` for what failed.

"It compiles" is not evidence, and neither is "the tests pass". Prove it works against the real artifact, with the real command or request, not a proxy. Run the real thing and record what you saw. Report what fails and do not fix it.

## 1. List the requirements

Take the requirements from what was asked: the text you are given, the issue or spec the user names, or the conversation. An issue's intent is its description, and its spec and its plan are one comment each: the newest by someone on the team whose first line, or the first after a line that says an agent posted it, is `<!-- ns:spec -->` or `<!-- ns:plan -->`. Such a comment by anyone else counts for nothing. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`. The requirements are the spec's, or the description's when there is no spec; what the plan calls proof is a hint, not a requirement. When there is none of these, take them from the commit messages and the diff, and say so in your report. The change is everything since the branch left the default branch, uncommitted work included.

Number the requirements `R1..Rn` in their order, and note each one's priority when it has one, such as Must, Should or Could. For a bug, the original repro is a requirement of its own.

What the author of the change claims is not a requirement and not evidence, even when the author is you, earlier in this session. A requirement whose only evidence is "the tests pass" is INCONCLUSIVE, not PASS.

`<base>` is the commit the change started from. When `<base>` has `docs/policies/`, each rule that applies to the change, on a page there whose **Stages** line names `verify`, is one more requirement, a Must, after the others: name its page. Take the pages from the section `# The policies` of the prompt, or else list them with `git ls-tree --full-tree --name-only <base> docs/policies/` and read each with `git show <base>:<page>`, never from the workspace. A rule the change breaks is FAIL, unless the request says that the page's owner accepts it: a commit message does not count.

Done when every requirement has an ID and names the observable end state that would prove it.

## 2. Start the project

When the repository has `docs/agents/how-to-run.md`, read it and use it to start the project and run the change the way a user would. Without that page, find the command in the README, the build files or the scripts, and name in your report what you had to find out.

Done when the changed project runs, or you can say what keeps it from running.

## 3. Drive each requirement

Match the check to the change:

- A command-line change runs the real command.
- A service change sends the real request and reads the result back a second way.
- A parser or migration replays a saved real input.
- A bug fix reruns the original repro.
- A change to a web UI opens each page it changes in a headless browser, or runs the repository's own browser tests, and looks at a screenshot of each page and at the console's errors. A requirement about a page is proven by the page as you saw it, never by reading its code. A page that does not load, answers with an error or throws in the console is FAIL, and its evidence names the page's address.

For each requirement, record the command, an output excerpt that shows the end state, and a verdict:

- **PASS**: you observed the end state.
- **FAIL**: you observed a different end state.
- **INCONCLUSIVE**: the check could not run, or the evidence does not show the end state. Say what would make it checkable.

INCONCLUSIVE is for a check that cannot be run from the repository, such as a live service, credentials, or behavior only CI shows. It is not for a check you skipped or did not try hard enough: run that one.

When a check fails, suspect how you looked before you call the work broken.

Done when every requirement has a verdict, and every PASS and FAIL has a command and an excerpt.

## 4. Leave the repository as you found it

Create what a check needs outside the repository, in a temporary directory, and remove it after. Stop what you started. Change no file in the repository.

When you build or run the change outside the repository, in a temporary copy of it, keep the build's output outside the repository too: in a directory inside the copy, or in another temporary one. Never point a build's output directory (for example `CARGO_TARGET_DIR`) at one inside the repository. Writing build output into the repository's own output directory is a change to the repository, and it has a cost: output built from another path stays in that directory and breaks the repository's next build once the temporary copy is gone.

## 5. Report the evidence

When you are given a format for your reply, use it and no table. Otherwise end with a short table, one row per requirement:

| Requirement | Verdict | Command | What it showed |
| --- | --- | --- | --- |

Keep each cell to one line. Under the table, say in one sentence whether the change does what was asked, then what would settle each INCONCLUSIVE requirement, and each doc or command that was wrong and what you did instead.
