---
name: ns-sdlc-spec
description: Turn a vague idea or issue into a spec a builder can work from, by asking the user until the goal and the edges are settled, and show it in the conversation for them to approve. Use when the user asks for a spec or requirements, or wants something built that is too vague to pass or fail.
---

# Spec

**Stage**: spec, after intent. **Reads**: the intent, or the request when there is none, and the code it touches. **Leaves**: the spec and the user's approval of it, as one comment on the issue or in the file of the intent. **Next**: `ns-sdlc-plan`, or `ns-sdlc-build` when there is nothing to cut.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `spec` before you start, and work to its rules. Make each rule that applies a requirement, and end the spec with a line that starts **Policies**: the pages you applied, and each rule that cannot be met and why, which only the page's owner can accept. When two rules contradict each other, the spec stops: name both and their owners, and ask for no approval until they settle it.

The request is the text you are given, the issue the user names, or the idea in the conversation. The user reads the spec here, in the conversation, never in a file.

For a bug, `ns-troubleshoot` writes the spec, unless its cause is known and only what the fix should do is still open.

## 1. Settle what is asked

Grill the user first, as `ns-grilling` says, until the goal, the edges, what is out of scope and each design choice that is theirs to make are settled. When the request is an intent, start with its open questions, and keep to its constraints. Read the code the request touches before you ask about it, and ask only what the code cannot tell you. For a request that adds a list to an interface other code calls, settle whether it can grow without bound, and write the paging that follows into the spec as a requirement.

Done when nothing the spec needs is left silently assumed.

## 2. Write the spec

Use these sections, in this order, and leave out one of 3 to 5 that would say nothing:

1. **Goal**: one or two sentences on the outcome a person gets, never the mechanism.
2. **Requirements**: grouped as Must, Should, Could and Won't. Each line is something a tester can pass or fail. Where a person uses the thing, add a story: "As a …, I want …, so that …".
3. **Design**: the shape of the solution, as far as a person must agree to it before it is planned: the parts and how they meet, the interfaces and formats others see, and each choice with the reason it won. Which files change and in what order is the plan's.
4. **What could go wrong**: how it can fail or be misused, what that costs, and what the design does about it.
5. **Concerns**: everything the user should know before they approve, each with what you propose: two requirements that contradict each other, a rule that cannot be met, a cost or a risk they may not expect.
6. **Out of scope**: what the user ruled out, so the builder does not build it.
7. **Open questions**: each open question of the intent and its answer, and any question that came up since. Ask what only the user can answer now. One that they leave open is carried forward: say who can answer it, and what is built until then, which breaks no policy.

A requirement says what is true when the work is done and names no mechanism: that is the design's.

Done when every requirement can be passed or failed, and each open question of the intent is answered or carried forward.

## 3. Confirm, then keep it

Show the user the whole spec in the conversation, the concerns first, and ask them to approve it or say what to change. Revise and show it again until they approve. Only then keep it, and nowhere else:

- **For an issue**: as one comment on it: the line `🤖 *Posted by nightshift, an AI agent.*`, an empty line, `<!-- ns:spec -->` alone on its line, and the spec below. When someone on the team already left such a comment, edit the newest in place, so there is one current spec. Never change the description: it is the intent, in the words of the person who asked.
- **Without a forge**: in the file that holds the intent, below it, under the heading `# Spec`, in place of the one there. With no such file, make one: `docs/plans/<idea>.md`, or where the repository keeps its plans.
- **With neither an issue nor a file to go by**, ask where to keep it, with the approval.

## 4. Record the approval

Only a person approves a spec, and nothing is planned or built from one that none did. Skip this step when you were given a file to write: `ns` then asks them itself. Record the approval only when the user said, in this conversation and after they saw the whole text, that they approve it. Silence, a "looks good" about one part, or your own judgement is no approval.

- **For an issue, with `ns`**: `ns unit show <unit>` gives the spec as it is kept, with its fingerprint. When it is the text the user approved, run `ns unit approve <unit> --spec <fingerprint> --note "<their words>"`. When `ns` says that the repository lacks the factory, do as without `ns`.
- **For an issue, without `ns`**: add a comment that starts with the line `🤖 *Posted by nightshift, an AI agent.*` and an empty line, then says that the user approved the spec, on which date, and their words.
- **In a file**: under the heading, a line `**Approved**: <who>, <date>`.

An approval is for the text they saw. When the spec changes afterwards, in anything but its marker, show it and ask again; in a file, take the line out first.

Then stop: building it is a new request.
