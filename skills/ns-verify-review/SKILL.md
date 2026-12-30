---
name: ns-verify-review
description: Have the findings of a review checked by new agents that did not raise them, one for each finding, and give each a verdict, confirmed or not confirmed, with its evidence. Use whenever there are findings of a review, pasted, on a change request or your own, when the user asks "are they right?" or which are real, and before you report, post or fix them, also when they are few and look easy to check yourself. Not for finding defects, which `ns-sdlc-review` does, and never on your own in a session `ns` started.
---

# Verify a review

Find out which findings of a review are real, so that only those reach the author. Start one new agent for each finding, with the tool your harness has for that (`Agent` or `Task` in Claude Code), and report its answer, not your own. If you are such an agent, given one finding to check, do step 3 alone. Change nothing in the repository.

## 1. Put the findings together

Take the findings of every review you are given, and make one of those that are about the same defect, with each place and all the evidence they give. How many reviewers raised it is not evidence.

## 2. Start one new agent for each finding

Each finding gets one, also when it is the only one, looks easy or was run by its reviewer: who wrote or has read the review is no fresh eye. Start the agents side by side, and tell each:

- the finding with the evidence the review gives, and nothing of who raised it, how many did or what you think of it;
- the whole request, word for word, or the command that prints it: the issue, the spec or what the user said, and with none of these the full text of the commit messages (`git log --format=%B`). A commit's title is not the request: the lines under it say what callers may do and what was left out;
- the change, as the command that shows it, and where the coding standards are;
- in these words: "Load the skill `ns-verify-review` and do its step 3 for this finding. Run code, its tests too, only in a temporary copy of the repository. Answer `confirmed`, `not confirmed` or `not settled`, with the evidence."

Only when you have no tool that starts an agent, check the findings yourself, and say in your report that you checked your own findings.

Done when every finding has an agent's answer.

## 3. Check one finding

Judge it on its merits: any evidence it comes with is a claim to check. Read the change, what its author says of it and the code in the workspace, and change nothing.

Confirm it only when the defect is in the change as the finding says, the request does not ask for it or allow it, and it is Critical (the change breaks, loses data or opens a hole) or Important (it misses a requirement of the request or a test the change needs). A comment or a doc the change adds that nobody needs, by the coding standards, is Important too. Do not confirm a finding that is only style or preference, a guess about what a run would do that the code does not bear out, or a disagreement with a choice the author defends with a sound reason.

Settle it with evidence when you can:

- **Run it**: do what the finding says goes wrong in a temporary copy of the repository, with the build's output inside the copy, and remove the copy after. A test run in the repository itself leaves files there, such as `__pycache__`. A failed try to reproduce it is no evidence against it: name what stops it.
- **Trace it**: follow the code, line by line, from what sets the defect off to the harm, or to the line that stops it.

Answer with the verdict and the evidence: the command and its output, or the lines. When neither way settles it, say so, with what is missing.

## 4. Judge what is left

Only a finding that nobody could settle is put to a vote: two more agents that did not raise it judge it as in step 3, and the majority of the three decides. As soon as one of them settles it with evidence, that verdict stands, whatever the others think.

## 5. Report

When you are given a format for your reply, use it. Otherwise list the confirmed findings with their evidence, the Critical ones first, then the others with one line each on why they are not confirmed. Say for each who checked it, a new agent or you, and which were decided by a vote.
