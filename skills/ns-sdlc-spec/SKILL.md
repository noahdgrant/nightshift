---
name: ns-sdlc-spec
description: Turn a vague idea or issue into a spec a builder can work from, by asking the user until the goal and the edges are settled, and show it in the conversation for them to approve. Use when the user asks for a spec or requirements, or wants something built that is too vague to pass or fail.
---

# Spec

**Stage**: spec, after intent. **Reads**: the intent, or the request when there is none, and the code it touches. **Leaves**: the spec the user approved, where they want it kept. **Next**: `ns-sdlc-plan`, or `ns-sdlc-build` when there is nothing to cut.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `spec` before you start, and work to its rules. Make each rule that applies a requirement, and end the spec with a line that starts **Policies**: the pages you applied, and each rule that cannot be met and why, which the user must accept.

You turn one vague request into a spec: the text you are given, the issue the user names, or the idea in the conversation. The user is in this session with you and reads the spec here, in the conversation, never in a file.

For a bug whose cause is not known, `ns-troubleshoot` writes the spec: use that skill instead. A bug comes here when its cause is known and what the fix should do is still to be decided.

## 1. Settle what is asked

Grill the user first, as `ns-grilling` says, until the goal, the edges and what is out of scope are settled. When the request is an intent, start with its open questions, and keep to its constraints. Read the code the request touches before you ask about it, and ask only what the code cannot tell you. For a request that adds a list to an interface other code calls, settle whether it can grow without bound, and write the paging that follows into the spec as a requirement.

Done when nothing the spec needs is left silently assumed.

## 2. Write the spec

Use these sections, in this order:

1. **Goal**: one or two sentences on the outcome a person gets, never the mechanism.
2. **Requirements**: grouped as Must, Should, Could and Won't. Each line is something a tester can pass or fail. Where a person uses the thing, add a story: "As a …, I want …, so that …".
3. **Out of scope**: what the user ruled out, so the builder does not build it.
4. **Open questions**: what only the user can answer. Leave none open; if one remains, ask it now.

Say what is true when the work is done, never how to build it. Choosing the design comes later.

Done when every requirement can be passed or failed and nothing in it names a mechanism.

## 3. Confirm, then write

Show the user the whole spec in the conversation, and ask them to approve it or say what to change. Revise and show it again until they approve. Only after they approve, write it where they want it kept, such as a file or the issue it came from. When you are not told where, ask with the approval, and write nothing anywhere else. Then stop: building it is a new request.
