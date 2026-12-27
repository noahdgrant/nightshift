feat: a build reads the spec and the plan of its unit

People edit the description of an issue to add the spec and the plan, and what the author asked for is lost.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: the spec and the plan of a unit are a comment each on its issue, and `mill build` puts both in the brief of its session, after the description.
- Must: a unit with neither comment builds from its description, as today.
- Must: `mill build` never changes the description.

## Design

When an issue has several specs or several plans, the newest is used.
