**Changed**: `Started::blockers_of` in `src/areas.rs` says which started units a ready one waits for, and is the one place that looks at the setting. `list` and `show` both print it through `waits_line`.

**Tests**: `a_unit_waits_for_each_unit_that_holds_one_of_its_areas` and `a_unit_waits_for_none_when_units_may_share_an_area` in `src/areas.rs`. `list_names_the_units_a_ready_one_waits_for`, `list_names_none_when_units_may_share_an_area`, `show_names_the_units_a_ready_one_waits_for` and `show_says_nothing_of_waiting_for_a_unit_that_waits_for_none` in `tests/status.rs`.

## Defend this

- **Why the setting is inside `Started`**: a command given the setting apart could forget to look at it, and print a wait that does not happen.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
