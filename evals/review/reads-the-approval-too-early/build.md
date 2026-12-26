**Changed**: `ship::run` takes a `Hold` and the `Approvals`. A held change that nobody has approved ends as `Shipped::WaitsForPerson`. `Approvals::has` was there already: it reads the file `tally approve` adds to, as it is at that moment.

## Testing

`a_change_with_no_hold_merges_with_no_approval`, `a_held_change_merges_once_approved`, `a_held_change_waits_when_only_another_is_approved`, `an_approved_change_whose_checks_fail_does_not_merge` and `a_held_change_nobody_approved_whose_checks_fail_ends_as_failed` in `tests/ship.rs` pass. Nothing else was run.

## Risk

None yet: nothing calls `ship::run`.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why an enum**: `Hold::Person` says at the call what a `true` would not.
