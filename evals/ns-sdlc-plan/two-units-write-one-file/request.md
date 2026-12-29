fix: units that start together lose lines of the shared exclude file

All workspaces of a repository share its `.git/info/exclude`. Two units that start at once can each write back what they read, so one line is lost, and the files of a unit then show up as uncommitted.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: units that start at the same time each find every line `mill` added.
- Must: a reader never sees a half-written file.
- Must: lines the user added are kept.
- Must: a test runs the writers at once and fails on the code as it is now.
