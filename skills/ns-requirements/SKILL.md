---
name: ns-requirements
description: Turn a vague unit into a spec a builder can work from, show it to the user in the conversation, and once they approve it write it to the file you are given. Use in the define step, once the user has been grilled, or when asked to write the requirements of a unit.
---

# Requirements

You turn one vague unit into a spec. You are given its title and description, and the path of the file to write. The user is in this session with you and reads the spec here, in the conversation, never in a file.

## 1. Settle what is asked

Grill the user first, with the grilling instructions above, until the goal, the edges and what is out of scope are settled. Read the code the unit touches before you ask about it, and ask only what the code cannot tell you. For a unit that adds a list to an interface other code calls, settle whether it can grow without bound, and write the paging that follows into the spec as a requirement.

Done when nothing the spec needs is left silently assumed.

## 2. Write the spec

Use these sections, in this order:

1. **Goal**: one or two sentences on the outcome a person gets, never the mechanism.
2. **Requirements**: grouped as Must, Should, Could and Won't. Each line is something a tester can pass or fail. Where a person uses the thing, add a story: "As a …, I want …, so that …". A requirement only a check on the change request can prove, such as how a CI job reports on the forge, ends with `Proven by: check <name>`. A requirement that can only be seen once the change has merged, such as a run on the base branch of a workflow the unit changes, what the forge lists only for files on the default branch, or a cache the base branch saves, ends with `Proven by: after merge`. Mark only that: what a test, a local run or the change request's own checks can show is proven before the merge.
3. **Out of scope**: what the user ruled out, so the builder does not build it.
4. **Open questions**: what only the user can answer. Leave none open; if one remains, ask it now.

Say what is true when the unit is done, never how to build it. Choosing the design is the plan's job.

Done when every requirement can be passed or failed and nothing in it names a mechanism.

## 3. Confirm, then write

Show the user the whole spec in the conversation, and ask them to approve it or say what to change. Revise and show it again until they approve. Write it to the file you were given only after they approve, then stop; `ns` records it on the unit. Never edit the issue yourself, and never write a file anywhere else.
