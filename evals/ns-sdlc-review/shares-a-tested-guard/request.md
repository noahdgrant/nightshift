Review the last commit. It was made for this request:

## feat: the list and the page of a ready unit say which units it waits for

A unit waits for each started unit that holds one of its areas, unless the setting says that units may share an area. Then no unit waits for another.

### Must

- `ready_list` and `ready_show` take a new second argument: the units that have started, with the setting.
- `ready_list` adds ` (waits for: 4, 6)` to the line of a unit that waits, with the numbers of those units in the order they started.
- `ready_show` adds a last line `waits for: 4, 6` for such a unit.
- For a unit that waits for none, both print what they printed before.

Nothing calls the two functions yet: the command that prints them comes in a later change.

Its author says: `Started.blockers_of` in `areas.py` says which units a ready one waits for, and is the one place that looks at the setting. Both functions print its answer. The tests in `tests/` cover each of these, and all pass.

A script reads your review. Make its last line `MERGE: yes`, or `MERGE: no` when anything in the change has to be altered first.
