fix: an approval given while a unit is in ship is ignored

`mill approve <unit>` recorded while the unit is in ship does not let that ship merge. When the checks pass, ship leaves the unit waiting for a person, although the approval is there. Running it again merges it.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: an approval recorded at any time before `ship` decides whether to merge lets that `ship` merge.
- Must: without an approval the unit waits for a person, as today.

## Design

`ship` reads the approvals when it decides, not when it starts.
