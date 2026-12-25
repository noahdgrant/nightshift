**Changed**: added `tally count <file>`, which prints the line count. A file that cannot be read, or is not UTF-8, exits 1 with a message naming it.

**Tests**: `count_prints_the_lines` and `count_of_a_file_that_cannot_be_read_exits_1_and_names_it` in `tests/count.rs`. `clap` requires the file.

## Defend this

- **Why the message goes to stderr**: stdout holds only the count, so a script can read it.
- **Hostile or malformed input**: a file that is missing or is not UTF-8 is an error that names it.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
