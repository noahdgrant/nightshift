---
name: ns-design-doc
description: Cut a unit's spec into ordered vertical slices, each a thin working change that can be built and proven alone. Use in the plan step, or when asked to slice a unit.
---

# Plan

You cut one unit into slices. You are given its title and its description, which holds the spec. Read the code it touches and change nothing.

## 1. Find where it lands

Read the code the spec touches. Find how the repository already does each job the spec needs, and plan to follow that. Read `docs/agents/` when the repository has it.

Done when you can name the files or modules each requirement lands in.

## 2. Cut vertical slices

A slice is one thin change through every layer it needs that delivers one behaviour a test or the real surface can show.

- The first slice is the thinnest path that works from start to end.
- Each later slice builds on the ones before it and can be built alone.
- A slice is never "set up", "refactor" or "write tests" by itself: that work belongs inside the slice that needs it.
- A requirement that is too large for one sitting is cut again.
- For a unit that builds or changes a network service, the slices include the always items at each boundary the unit adds. Use `ns-service-design` for them.
- For a unit that adds or changes an interface other code calls, the first slice that touches it writes its contract, and each change to it is an addition. Use `ns-api-design` for it.
- For a unit that adds a module, a dependency or a boundary to a tool or service, the first slice that touches the boundary also creates its seam, so every later slice has a test that can reach it. Use `ns-architecture-design` for it.
- For a unit that adds or changes who may do what, each slice that adds an action also adds its permission and the check of it. Use `ns-permission-design` for them.

Done when every Must and Should requirement is covered by a slice and no slice covers nothing in the spec.

## 3. End with the slices

Answer with only the section below, starting at the `## Slices` line, and nothing before or after it:

```
## Slices

1. **<title>**: <the behaviour this slice adds>. Proof: <how a test or the real surface shows it>.
2. ...
```
