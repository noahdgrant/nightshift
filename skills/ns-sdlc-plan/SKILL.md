---
name: ns-sdlc-plan
description: Cut a spec into ordered vertical slices, each a thin working change that can be built and proven alone. Use when the user asks for a plan of a spec or an issue, or to cut a large change into steps.
---

# Plan

**Stage**: plan, after spec. **Reads**: the spec, or an intent that already says what passes or fails, and the code it touches. **Leaves**: the slices in the order to build them, as your answer. **Next**: `ns-sdlc-build`.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `plan` before you start, and work to its rules. After the slices, add a line that starts **Policies**: the pages you applied, and each rule no slice can meet and why.

You cut one spec into slices: the text you are given, the issue or file the user names, or what was settled in the conversation. Read the code it touches and change nothing.

## 1. Find where it lands

Read the code the spec touches. Find how the repository already does each job the spec needs, and plan to follow that. Read `docs/agents/` when the repository has it.

When an intent says nothing that can pass or fail, give no slices: say that it needs `ns-sdlc-spec` first, and stop.

Done when you can name the files or modules each requirement lands in.

## 2. Cut vertical slices

A slice is one thin change through every layer it needs that delivers one behaviour a test or the real surface can show.

- The first slice is the thinnest path that works from start to end.
- Each later slice builds on the ones before it and can be built alone.
- A slice is never "set up", "refactor" or "write tests" by itself: that work belongs inside the slice that needs it.
- A requirement that is too large for one sitting is cut again.
- For a spec that builds or changes a network service, the slices include the always items at each boundary it adds. Use `ns-service-design` for them.
- For a spec that adds or changes an interface other code calls, the first slice that touches it writes its contract, and each change to it is an addition. Use `ns-api-design` for it.
- For a spec that adds a module, a dependency or a boundary to a tool or service, the first slice that touches the boundary also creates its seam, so every later slice has a test that can reach it. Use `ns-architecture-design` for it.
- For a spec that adds or changes who may do what, each slice that adds an action also adds its permission and the check of it. Use `ns-permission-design` for them.

Done when every Must and Should requirement, or every one when they have no priority, is covered by a slice and no slice covers nothing in the spec.

## 3. End with the slices

Answer with the slices as a numbered list in the order to build them. For each one give a title, the behaviour it adds, and its proof: how a test or the real surface shows it. When you are given a format for your reply, use it.
