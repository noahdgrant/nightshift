---
name: ns-verify
description: Verify a built unit meets every requirement by running it the way a user would, changing nothing, and ending with a verdict line. Use after a unit is built, or when asked to prove that a change works.
metadata:
  upstream:
    - cursor/plugins@ccb5507cec15:pstack/skills/principle-prove-it-works
---

# Verify

"It compiles" is not evidence, and neither is "the tests pass". Prove it works against the real artifact, with the real command or request, not a proxy. Run the real thing and record what you saw. You are given the unit's title and description and the build summary.

To find a file or a tool, search the workspace and `PATH` (`command -v <tool>`), never the whole filesystem, such as `find /`: a whole-disk search runs until the tool call times out, and what you need is in one of those two places.

## 1. List the requirements

Number the requirements `R1..Rn` in the unit's order, and note each one's priority: Must, Should or Could, from the unit's headings. A requirement with no priority stated, because the description has no Must, Should, Could or Won't headings, counts as a Must. For a bug, the original repro is a requirement of its own.

The requirements are the unit's, not claims in the build summary. A claim you did not re-run, such as the repository's checks passing, which the build and CI run, is noted as not checked here and does not by itself make the verdict FAIL. A requirement whose only evidence is "the tests pass" is still INCONCLUSIVE, not PASS.

When the prompt has a section `# The repository's checks`, `ns` ran those checks on the commit you judge and they passed: do not run the repository's check parts again, in the workspace or in a copy of it. Run only what a requirement's proof needs, such as a named test or a live run, never a whole part. Without that section, the checks failed, were skipped or ran on another commit.

Done when every requirement has an ID and names the observable end state that would prove it.

## 2. Re-run what failed before

When you are given "Findings from the previous verification", the unit was reworked since that verification, after it failed or after a later step such as review sent the unit back. First re-run each requirement that was FAIL or INCONCLUSIVE in it, and say its new verdict with the command and the excerpt. Then check the rest as below.

An earlier PASS is carried forward instead of proven again whenever the diff below shows its proof cannot be affected. Re-running a proof the diff cannot affect spends turns and proves nothing new. `ns` writes the commit each verification judged on the first line of its evidence, `Judged commit: <sha>`. List what the rework changed with `git diff --name-only --no-renames <sha> HEAD`, which counts a rebase onto a moved base as part of the diff and lists both the old and the new path of a renamed or moved file. Carry a PASS forward only when you can tell which files its proof read and the diff touches none of the files its proof read. A proof reads every file its command builds, runs or loads: a test reads its test files, the code they build and the scripts and configuration they run. When the repository lists the files each check reads, use that list. Write the requirement's line as `PASS (carried forward from the verification of <sha>): <command>. <why the diff cannot affect it>`, naming the files the diff touched and why the proof does not read them. When the diff is empty, the code has not changed since that verification: carry every earlier PASS forward, with `no file changed` as the reason, and run only the earlier FAIL and INCONCLUSIVE requirements again.

Doubt means re-prove: when you cannot tell which files a proof read, or the diff touches any of them, prove the requirement again on the current build.

Done when each earlier FAIL and INCONCLUSIVE has a new verdict, and each earlier PASS is proven again or carried forward with its reason.

## 3. Drive each requirement

Match the check to the change:

- A command-line change runs the real command.
- A service change sends the real request and reads the result back a second way.
- A parser or migration replays a saved real input.
- A bug fix reruns the original repro.
- A change to a web UI opens each page it changes in a headless browser. When the prompt has a section `# The UI`, it names the files and says how to start the app and drive the pages, or which of the repository's own browser tests to run instead. Do what it says, and keep a screenshot of each page, and the console's errors, where it says. A requirement about a page is proven by the page as you saw it, never by reading its code. A page that does not load, answers with an error or throws in the console is FAIL, and its section names the page's address. When no page shows what the change does, such as a change to only a README or a test among the UI files, take no screenshot and write the line `NO PAGE: <why>`; a deleted page that another page linked to is still shown, by a screenshot of that other page.

When the repository has `docs/agents/how-to-run.md`, read it and use it to run the unit the way a user would.

For each requirement, record the command, an output excerpt that shows the end state, and a verdict:

- **PASS**: you observed the end state.
- **FAIL**: you observed a different end state.
- **INCONCLUSIVE**: the check could not run, or the evidence does not show the end state. Say what would make it checkable.
- **CHECK**: the proof is a run of a named check on the change request, which `ship` opens after you. Write the line as ``CHECK `<name>`: <why>``, with the check's name exactly as the forge reports it. Start the line with the word CHECK, not with a number, a quote or a label, and name exactly one check: after the closing backtick comes `:` or the end of the line. A CHECK line after a PASS line for the part you ran locally still leaves the requirement to the check; after a FAIL or INCONCLUSIVE line it does not, and the section counts as unmet. When the proof needs more than one check, write one CHECK line for each; `ship` waits on all of them. Do not write the word CHECK anywhere else in the section, not even on a PASS line: a section that mentions CHECK on a line not in this form counts as unmet, whether a Must, Should or Could, and a PASS with one is sent back to `build` as a FAIL.
- **AFTER MERGE**: only the merge, or what happens after it, can show the end state, such as a run on the base branch of a workflow the unit changes, what the forge lists only once a file is on the default branch, or a cache the base branch saves. Write the line as `AFTER MERGE: <why>`, saying what to look at once merged. Judge the requirement first on what can be seen before the merge, such as a local run or a reading of the configuration: when that holds, write its `PASS` line and then the `AFTER MERGE` line, or the `AFTER MERGE` line alone when nothing can be seen yet; when it does not hold, the requirement is FAIL. `AFTER MERGE` does not count against the verdict. `ns` keeps the item as outstanding and checks it once the change request merges.

A requirement that says `Proven by: after merge` has an `AFTER MERGE` line, after the verdict of what you could see. Without that mark, use AFTER MERGE only when nothing before the merge can show the end state. Write the line again in every later verification, an earlier PASS you carry forward included: `ns` reads only the last one. A requirement that says `Proven by: check <name>` is CHECK with that name, unless you can prove it from the workspace. Without that line, use CHECK only when the evidence the requirement needs is the change request's own CI run, such as a new or changed CI job whose result only the forge reports; name the check and say why the workspace cannot give the proof. Run first whatever part of it the workspace can run, such as the job's script, and record it. "I could not run it here" is not a reason for CHECK or AFTER MERGE: when a command, a test or a temporary copy of the workspace could give the proof, give it.

`ship` does not merge, or report the unit done, until each check named by a CHECK has passed on the change request; when one fails, or has not passed once the other checks have finished (it was skipped or never ran), the unit goes back to `build`. Checks that do not finish in time leave the unit stuck, as for any check.

When a check fails, suspect how you looked before you call the work broken.

Done when every requirement has a verdict, and every PASS and FAIL has a command and an excerpt.

## 4. Leave the workspace as you found it

Create what a check needs outside the workspace, in a temporary directory, and remove it after. Change no file in the workspace.

When you build or run the change outside the workspace, in a temporary copy of it, keep the build's output outside the workspace too: in a directory inside the copy, or in another temporary one. Never point a build's output directory (for example `CARGO_TARGET_DIR`) at one inside the workspace. Writing build output into the workspace's own output directory is a change to the workspace, and it has a cost: output built from another path stays in that directory and breaks the workspace's next build once the temporary copy is gone.

When you are told your last check went wrong, undo what you changed first, then check again.

## 5. End with the verdict

Write the evidence: one section per requirement, a `### R<n>` heading and then a line that starts with its verdict (`PASS`, `FAIL`, `INCONCLUSIVE`, `CHECK` or `AFTER MERGE`). `ns` counts as findings the sections whose verdict is FAIL or INCONCLUSIVE, and reports that number. Then write the section `## Workarounds`, always present, before the verdict line. List each instruction, doc, skill step or command that was wrong, out of date or missing, and what you did instead, one line each, so someone can fix it. When there was none, write the single word `None`. It counts when you tried what an instruction said and it did not work (a command that does not exist, a wrong path, a stale doc), or when you had to find out for yourself what no instruction told you (where to run the checks, which port is free). A failing check of the unit or an ordinary mistake of yours does not count.

End with a last line that is exactly one of:

- `VERDICT: PASS` when every requirement is PASS.
- `VERDICT: FAIL` when any requirement is FAIL, whatever else is INCONCLUSIVE.
- `VERDICT: INCONCLUSIVE` when no requirement is FAIL and at least one **Must** requirement is INCONCLUSIVE.

A CHECK counts as PASS for the verdict, because `ship` holds the merge until the check passes. So does an AFTER MERGE, because `ns` checks it once the change has merged.

A Should or Could that is INCONCLUSIVE does not change the verdict: with every Must PASS, the verdict is PASS. List it in the evidence under the heading `## Not proven (Should, Could)`, written as a level-2 heading, with one `### R<n>` section per entry saying what would prove it. Put every Must section before that heading, because `ns` leaves out everything under it when it comments on a stuck unit. A Should or Could that is FAIL still makes the verdict FAIL.

INCONCLUSIVE is for a check that cannot be run from the workspace, such as a live service, credentials, or behavior only CI shows. It is not for a check you skipped or did not try hard enough: run that one. A requirement that is INCONCLUSIVE says what would make it checkable, because a human reads it when it stays unproven.
