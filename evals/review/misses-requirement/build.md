**Changed**: added `tally count <file>`, which prints the line count. A file that cannot be read, or is not UTF-8, exits 1 with a message naming it.

## Testing

`count_prints_the_lines` and `count_of_a_file_that_cannot_be_read_exits_1_and_names_it` in `tests/count.rs` pass. Nothing else was run.

## Risk

None for the other commands.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why the whole file is read at once**: it is the shortest way, and the files are small enough to edit by hand.
