Review the last commit. It was made for this request:

## fix: a unit that waits for two areas is listed and counted once

A unit that waits for two areas is shown twice: `units_list` prints its number on two lines, and `units_count` counts it as two units.

### Must

- `units_list` prints a unit once, however many areas it waits for.
- `units_count` counts a unit once, however many areas it waits for.

Its author says: Both functions go through the new `units`, which takes each unit once. `test_a_unit_that_waits_for_two_areas_is_listed_once` is new and fails without the fix. `test_the_units_that_wait_are_counted` has two units and expected 3, which was the bug, so it now expects 2. `test_the_units_that_wait_are_listed` now looks for the line of each unit. All three pass.
