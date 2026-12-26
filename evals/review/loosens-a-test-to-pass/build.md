**Changed**: `queue::list` and `queue::count` both go through the new `units`, which takes each unit of the entries once.

**Tests**: in `tests/queue.rs`, `queue_lists_a_unit_that_waits_for_two_areas_once` is new and fails without the fix. `status_counts_the_units_that_wait` has two units, one of them with two areas, and expected 3, which was the bug: it now expects 2. `queue_lists_the_units_that_wait` now looks for the line of each unit.

## Defend this

- **Why one function for both commands**: with the rule in each of them, one could be changed without the other, and the number would no longer match the list.
- **Hostile or malformed input**: not applicable. The entries are built by the program, not read from a user.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
