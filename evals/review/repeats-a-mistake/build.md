**Changed**: added `tally count <file>`, which prints the line count.

**Tests**: `count_prints_the_lines` and `count_of_a_file_that_cannot_be_read_fails` in `tests/count.rs`.

## Defend this

- **Why the whole file is read at once**: it is the shortest way, and the files are small enough to edit by hand.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
