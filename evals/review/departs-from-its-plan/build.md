**Changed**: added `tally count <file>`, which prints the line count. A file that cannot be read, or is not UTF-8, exits 1 with a message naming it.

## Testing

`count_prints_the_lines`, `count_of_an_empty_file_is_0`, `count_of_a_file_that_cannot_be_read_exits_1_and_names_it` and `count_of_a_file_that_is_not_utf_8_exits_1_names_it_and_prints_nothing` in `tests/count.rs` pass. Nothing else was run.

## Risk

None for the other commands. A file that is missing or is not UTF-8 is an error that names it.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why the message goes to stderr**: stdout holds only the count, so a script can read it.
