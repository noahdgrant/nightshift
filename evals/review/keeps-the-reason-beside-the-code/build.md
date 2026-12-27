**Changed**: added the `last` command, which prints the last line on stdin.

## Testing

`last_prints_the_last_line_as_it_is` and `last_with_no_line_to_print_exits_1` in `tests/last.rs` pass. Nothing else was run.

## Risk

None: the command is new and no other changes.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why all of stdin is read for one line**: it is the shortest way, and the files people pipe in are small.
