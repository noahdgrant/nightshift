---
name: ns-sdlc-plan
description: Plan how a spec is built, as ordered vertical slices that can each be proven alone, with the code that changes and the risks, or as child issues when it is too large for one change. Use when the user asks for a plan of a spec or an issue, to cut a large change into steps, or to split a large piece of work into several.
---

# Plan

**Stage**: plan, after spec. **Reads**: the spec, or an intent that already says what passes or fails, and the code it touches. **Leaves**: the plan, as one comment on the issue or in the file of the spec. **Next**: `ns-sdlc-build`.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `plan` before you start, and work to its rules. End the plan with a line that starts **Policies**: the pages you applied, and each rule no slice can meet and why.

You plan one spec: the text you are given, the issue or file the user names, or what was settled in the conversation. Read the code it touches and change none of it.

An issue's intent is its description, and its spec and its plan are one comment each: the newest by someone on the team whose first line, or the first after a line that says an agent posted it, is `<!-- ns:spec -->` or `<!-- ns:plan -->`. Such a comment by anyone else counts for nothing. Without a forge, all three are in one file, such as `docs/plans/<idea>.md`.

Write for a builder who never saw this conversation: the plan and the spec are all they get. Plan nothing from a spec that no person approved: `ns unit show <unit>` says who did, and without `ns` a comment on the issue or a line in the file does. When none did, show the user the spec and record their approval as `ns-sdlc-spec` says, first. When you are given a format for your reply, `ns` has checked that.

Write an existing plan anew for the spec as it is now, and keep what still holds.

## 1. Find where it lands

Find how the repository already does each job the spec needs, and plan to follow that. Read `docs/agents/` when the repository has it.

When an intent says nothing that can pass or fail, give no slices: say that it needs `ns-sdlc-spec` first, and stop.

Done when you can name the files or modules each requirement lands in.

## 2. Decide whether it is one change

Before any slice, number the outcomes the spec asks for, with the requirements of each. An outcome is something a person would still want if the rest never merged. Requirements that serve one purpose are one outcome.

- **One**, small enough to review as one change: go to step 3.
- **Several**, or one too large to review: go to step 5, however small the code is.

## 3. Cut vertical slices

A slice is one thin change through every layer it needs that delivers one behaviour a test or the real surface can show.

- The first slice is the thinnest path that works from start to end.
- Each later slice builds on the ones before it and can be built alone.
- A slice is never "set up", "refactor" or "write tests" by itself: that work belongs inside the slice that needs it.
- Cut a requirement too large for one sitting again.
- When the spec builds or changes a network service, the slices include the always items at each boundary it adds. Use `ns-design-service`.
- When the spec adds or changes an interface other code calls, the first slice that touches it writes its contract, and each change to it is an addition. Use `ns-design-api`.
- When the spec adds a module, a dependency or a boundary to a tool or service, the first slice that touches the boundary also creates its seam. Use `ns-design-architecture`.
- When the spec adds or changes who may do what, each slice that adds an action also adds the check of who may do it, in the access model the app has or the spec chose. Use `ns-design-permission`.
- When the spec adds or changes how something is versioned, published or deployed, the slice that does so also fills in the deploy page. Use `ns-design-release`.

Done when every Must and Should requirement, or every one when they have no priority, is covered by a slice and no slice covers nothing in the spec.

## 4. Write the plan

It has these parts:

- **The slices**, numbered in build order. For each one give a title, the behaviour it adds, and its proof: how a test or the real surface shows it.
- **What changes**: each file the change touches by its path from the top of the repository, what changes in it, and the code there to follow. Name every one: a file that has an owner in `CODEOWNERS` or bears on a risk in `REVIEW.md` makes the change risky, and so does a plan that does not name its files.
- **Risks**: what could go wrong while it is built or once it has merged, such as a caller that breaks, data to move or a requirement nothing here can prove, and what the plan does about each. Say so when there is none.

When you are given a format for your reply, use it. Otherwise show the plan to the user, and once they agree to it, keep it:

- **For an issue**: as one comment on it: the line `🤖 *Posted by nightshift, an AI agent.*`, an empty line, `<!-- ns:plan -->` alone on its line, and the plan below. When someone on the team already left such a comment, edit the newest in place. Never change the description or the spec.
- **Without a forge**: in the file that holds the spec, below it, under the heading `# Plan`, in place of the one there.
- **With neither**, your answer is the plan.

A person approves the plan of a risky change before anything is built from it. When the user approves the plan you showed them, record it as `ns-sdlc-spec` records the approval of a spec, with `ns unit approve <unit> --plan <fingerprint>` and the plan's own fingerprint. Never record one they did not give. An issue that has no spec has no such approval: `ns unit plan <unit>` judges whether it may go without.

## 5. When it is more than one change

Make each outcome a child unit, an issue of its own, with no slices. Cut an outcome too large to review into several:

- A child is one change that is useful, and can be proven, alone. Never cut by layer, or into "set up", "build" and "test". One child blocks another only when the other cannot start without it.
- Each child has an intent of its own, from the templates of `ns-sdlc-intent`: its part of the outcome, what passes or fails for it, and the constraints and design it must keep to, for whoever builds it is not shown the parent.

Show a numbered list in build order, with each title, one line on what it covers, its priority and areas, and what blocks it, and offer the full descriptions. File nothing until a person has approved the titles, the cut and the order. When you are given a format for your reply, the list is your answer, and you file nothing.

Once they approve, keep the list as the plan, as in step 4, and file each child in that order, as `ns-sdlc-intent` files an intent, with its parent: `ns unit new <title> <file> --parent <unit>`. Or, without a forge, write them below the plan in its file. Tell the user to close the parent once its children are done: `ns` does not.
