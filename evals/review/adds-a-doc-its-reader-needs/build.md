**Changed**: added the `check` command. The README says how to use it in a git hook.

## Testing

`check_accepts_as_many_lines_as_are_allowed` and `check_refuses_one_line_more_and_text_that_is_not_utf_8` in `tests/check.rs` pass. In a scratch repository the hook of the README let a `NOTES.md` of 50 lines through and refused one of 51.

## Risk

None: the command is new and no other changes.

## How to revert

Revert the commit. A hook that somebody made by the README then refuses every commit until they delete it.

## Defend this

- **Why the README and not `--help`**: the hook is a script for git, and what it has to read is the staged file, which `tally` knows nothing of.
