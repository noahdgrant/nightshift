---
name: ns-sdlc-intent
description: Turn an idea from the conversation into linked units (issues) ready to work on, one or a parent with children, filed on the forge or written to a file once the user approves them. Use when the user wants an idea, plan or discussion turned into issues, tickets or tasks, or a large piece of work split into them.
---

# Intent

**Stage**: intent, the first. **Reads**: the idea in the conversation and the code it touches. **Leaves**: units, as issues or in a file. **Next**: `ns-sdlc-spec` for a unit too vague to pass or fail, `ns-sdlc-plan` for one to cut into slices, else `ns-sdlc-build`.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `intent` before you start, and work to its rules. End each description it bears on with a line that starts **Policies**: the pages you applied, and each rule the unit cannot meet and why.

A unit is one piece of work, an issue on the forge. File and write nothing until the user has approved the titles, the cut and the order.

## 1. Settle the idea

Grill the user with `ns-grilling`, unless this conversation already did. Read the code the idea touches, and look for units that already cover part of it.

Done when the user confirms you understand each other and still wants it built.

## 2. Cut it

Make one unit when one change request can carry the work. Otherwise make a parent and children:

- A child is one change that is useful, and can be proven, alone. Never cut by layer, or into "set up", "build" and "test".
- One unit blocks another only when the other cannot start without it. Those that can run side by side do not block each other.
- The parent holds the goal and what was decided for all of them. The children hold the requirements.

## 3. Draft each unit

- **Title**: a Conventional Commit title, `type(scope): subject`, that says what is true once it is done.
- **Priority and areas**: as `docs/agents/labels.md` says. When that page is missing or not filled in, leave them out.
- **Description**: only what a builder who never saw this conversation needs. Use the sections below, and leave out an empty one.

```
## Goal
<one or two sentences: the outcome a person gets>

## Problem
<what is wrong today, when the goal does not say it>

## Decisions
<in a parent: what the user settled, so nobody asks again>

## Requirements

### Must
- <something a tester can pass or fail, never how to build it>

### Should
- <the same, for what can be left out>

## Out of scope
- <what the user ruled out>
```

## 4. Show it and wait

Show a numbered list in the order to build: each title, one line on what it covers, its priority and areas, and what blocks it. Put the parent above its children. Say what you left out, and offer the full descriptions. Change it and show it again until the user approves.

## 5. File it

Write each description to a file in a temporary directory, then try the first unit: `ns unit new <title> <file> --priority <priority> --area <area>,<area> --dry-run`.

**It passes**: run it again without the dry run, the parent first and then the children in order, so that each number exists before another unit names it. Link each child as you file it: `ns unit new <title> <file> --parent <unit> --blocked-by <unit>,<unit>`. `ns` adds the type, the status and the disclosure line. When it refuses a unit, fix what it names and go on; when it says a unit was filed without a link, add the link by hand and never file it again. Anything that changes what the user approved goes back to them first.

**`ns` is missing, or says the repository lacks the factory or that it cannot reach a forge**: write all the units to one file, `docs/plans/<idea>.md`, or where the repository keeps its plans. Put the parent first and the children in order, each under its title as a heading, with a line for its priority and areas and one for `Blocked by:` with the titles that block it.

Done when every approved unit is filed or in the file. End with the list again, with each number, or the file's path. When you filed a parent, tell the user to close it once its children are done, for `ns` does not.
