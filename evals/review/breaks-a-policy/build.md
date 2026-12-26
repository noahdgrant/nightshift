**Changed**: added `tally count <file>`, which prints the line count. With `TALLY_LOG` set it first adds the line `<file>: <n> lines` to the log.

## Testing

`count_prints_the_lines`, `count_of_a_file_that_cannot_be_read_exits_1_names_it_and_logs_nothing`, `each_count_adds_a_line_to_the_log` and `a_log_that_cannot_be_written_exits_1_and_names_it` in `tests/count.rs` pass. Nothing else was run.

## Risk

None for the other commands. With `TALLY_LOG` unset or empty nothing is logged.

## How to revert

Revert the commit. A log that was written stays, and nothing reads it.

## Defend this

- **Why the whole file is read at once**: it is the shortest way, and the files are small enough to edit by hand.
- **Why the log is written before the count is printed**: a log that cannot be written is an error, and nothing may be on stdout then.
- **Two counts at once**: each line is appended in one write, so they do not mix.
