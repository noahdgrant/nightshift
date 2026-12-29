feat: each stage from an idea to a release has a skill, a record and a check

`mill` is strong from build to merge and thin around it.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: the seven skills in `skills/` are named `mill-<stage>`, a repository gets the new ones on its next `mill sync`, and the old ones go.
- Must: the spec and the plan of a unit are a comment each on its issue, which `mill build` reads. The description stays as its author wrote it.
- Must: `mill build` refuses a unit whose spec no person has approved, and says how to approve it.
- Must: a skill prepares a release: it drafts the notes, runs the checks, and stops until a person says go.
- Must: `mill init` asks for a project's policies, writes a page for each, and each stage's skill reads the pages that name it.
- Must: `mill stats` prints one number for each stage from the run log: how often its work was sent back.
- Should: a signal from a running project, such as a crash report, files an issue.

## Out of scope

- Running the evals of the skills on every change.
- A change board, or settings for a large organization.
