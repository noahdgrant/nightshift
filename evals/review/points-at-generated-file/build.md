**Changed**: `AGENTS.md` points agents at `.tally/state.md` for the current step.

## Testing

Nothing was run: the change is documentation only.

## Risk

None: only what agents read changes.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why `AGENTS.md`**: every agent reads it first.
