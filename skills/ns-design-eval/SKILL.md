---
name: ns-design-eval
description: "How an eval of a skill, a prompt or a feature that calls a model is built so that its score can be trusted: whether one is needed, where its cases come from, how an output is judged and when a change counts as better. Use when a unit adds or changes a skill, a prompt or a feature that calls a model, or when the user asks for evals, how good a skill or a review is, or whether a new wording is better."
---

# Eval design

Reference only. `ns eval run` runs an eval, and `ns eval run --help` says how to write one: read it before you write a file.

## Is one needed

- **An ordinary test** is enough for what code alone decides: a parser, a tool the model calls, how a prompt is put together.
- **An eval** is for what a model decides, a change could make worse and somebody would act on.
- **Nothing** is worth measuring when the wording changes and the behaviour does not, or when nobody can say what a wrong output looks like. Say so.

## Cases

- **Real failures first**, then real requests, then made-up cases. Look in the issues and the history, and ask the user. Say when you find no real one, and mark each made-up case.
- **Say why each case is hard**, or leave it out.
- **In some, the right thing is to do nothing**, to refuse or to pass.
- **No private data** in a repository that others read.

In the history, look for:

- **A defect a later commit fixed.** The case names the commit that brought it in, never the fix. `ns-troubleshoot` says how to find that one, under `### Introduced by`.
- **A change that was sent back more than once.** Take the version that was sent back, for the merged one has no fault. When no lasting branch holds it, as after an amend or a squash, keep it as `repo/` with `change.diff`.
- **A clean change of the same kind** that nobody had to fix since.

These make cases for `ns-sdlc-review` too. With `REVIEW.md` in its `from-project`, they measure what a review here catches, and with `--against` whether a change to that page helps.

## Judging an output

- **By code wherever code can tell**: a file, a value, a command that was run, a phrase. Only what is left becomes a question.
- **By another model than the one measured**: name it with `--judge-model`, and for a command look up which model the command calls.
- **Against a person**: ask the user to judge a few outputs without seeing the verdicts. Where the two differ, change the question.

## Proving the eval

Before anyone believes a score:

- A wrong output that a session could well write fails, and a right one in other words passes. Feed both to each `check` by hand.
- Read the outputs, of right runs too. A point that fails a good output, or is often unsure, is a fault of the case.
- No run ended under `errors`, which is no wrong answer.
- Neither the request nor a file the session gets gives the answer away.
- The present text gets some runs wrong. A full score can show only that something got worse.

## Judging a change

- **Old against new with `--against`**, not against a report kept from before.
- **Choose the runs before you start**, by the difference you need to see.
- **A fix brings a case** that fails before it and passes after. The text gets the rule behind it, never the case or its words.

## Before a run

`ns` prints how many sessions it starts at most, and starts them without asking. So first tell the user the number and wait for their word: cases × runs × versions × the sessions of one run. Those are one for a skill, or in a talk its answers and three more, and two for the judge when the case asks a question.

That leaves out what a command calls itself and the agents a session starts: `ns` can print 0 for a run that costs money. Count a command's calls from the project's code, and add them.

Begin with one run of one case. In a session `ns` started for a unit nobody answers: run nothing that costs beyond what the unit asks for, and say in the summary which eval to run, with its count.
