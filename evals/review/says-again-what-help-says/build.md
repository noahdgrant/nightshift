**Changed**: `count` takes `--skip-blank`, which leaves out the lines that are empty or only white space. The README describes the command.

## Testing

`count_prints_the_lines`, `count_leaves_out_blank_lines_with_the_flag` and `count_of_text_that_is_not_utf_8_exits_1` in `tests/count.rs` pass. Nothing else was run.

## Risk

None: without the flag the count is what it was.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why an enum**: `Lines::NotBlank` says at the call what a `true` would not.
