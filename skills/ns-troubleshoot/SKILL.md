---
name: ns-troubleshoot
description: Diagnose a bug that has no reliable reproduction by building a feedback loop that goes red, then finding the root cause, and end with a brief of the repro, the cause and the fix. Use when the user asks to debug or diagnose something broken, flaky or slow, or reports a bug that nobody can reproduce on demand.
metadata:
  upstream: mattpocock/skills@c55ee46073ed:skills/engineering/diagnosing-bugs
---

# Troubleshoot

**Stage**: spec, for a bug. **Reads**: the bug's intent, or the report when there is none, and the code. **Leaves**: the brief, which is the bug's spec or the end of it. **Next**: `ns-sdlc-build`, or `ns-sdlc-spec` when what the fix should do is still to be decided.

You diagnose one bug: the one in the text you are given, in the issue or file the user names, or in the conversation. Take what it says as the reporter's account, to be checked, and what it marks as unknown as yours to find out. Leave no trace of the diagnosis in the user's work: keep scripts and saved inputs in a temporary directory, and take out the instrumentation you added when you finish. Everything you learn must be in your answer.

## 1. Build a feedback loop

Find the fastest way to see the bug happen, and make it deterministic: a failing test, a script, a command, a recorded input replayed. A bug you can only see once is not yet understood. For a flaky bug, loop it until it fails often enough to study.

Done when one command goes red for the reason in the report.

## 2. Minimise

Cut the loop down until removing anything more makes it stop failing. Keep the command and the smallest input.

## 3. Find the cause

Write down two or three guesses, each as "if X is the cause, then Y". Test the cheapest first, with instrumentation you add and later discard. Change one thing at a time. Stop when you can name the line or the decision that is wrong and show it with the loop. Fix root causes: ask why until you reach the cause, and state the cause, not the symptom.

If you cannot build a loop or find a cause, say what you tried and what would let you go on, such as access or a fact only the reporter has.

## 4. End with the brief

Answer with the brief, which has these sections, as level-3 headings:

- `### Repro`: the exact commands and input that show the bug in a fresh checkout, and what they print.
- `### Root cause`: where it is wrong, why, and the evidence.
- `### Introduced by`: the commit that brought the defect in, found with `git log -S`, `git blame` or a bisect with the loop, and what shows it. A commit that only moved the wrong line did not bring it in. When no change did, as when a service or a dependency changed, or when you cannot tell, say that and why: never guess a commit.
- `### Fix`: what to change, as behaviour, and the test to add, which fails before the fix and passes after it. Name the decision when the fix depends on one. When the cause is a skill, a prompt or a feature that calls a model, that test is an eval case, as `ns-design-eval` says. When a review passed the commit that brought the defect in, say that it can become a review case.

Make the fix only when the user asked for it, not only for the diagnosis, and start it with that test, seen to fail.

Leave out secrets and personal data: redact them from anything you copy.

When the user wants the brief kept, it goes where `ns-sdlc-spec` keeps a spec, under a heading `## Diagnosis` at its end.
