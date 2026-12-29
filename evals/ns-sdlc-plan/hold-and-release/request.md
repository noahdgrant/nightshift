feat: a ready unit can be put on hold

I sometimes want to keep a ready unit from being started tonight without losing its spec.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: `status:hold` is a status `mill` knows, and `mill doctor` reports a repository that lacks its label.
- Must: `mill night` neither builds nor triages a unit with `status:hold`.
- Must: `mill unit hold <unit>...` gives each ready unit `status:hold`. `mill unit release <unit>...` gives each held unit `status:ready`.
- Must: a unit in any other status is refused with its status named, the others go on, and the command exits 1.

## Out of scope

- Holding a unit that is not ready, or that runs.
- Giving a unit back at a set time.
