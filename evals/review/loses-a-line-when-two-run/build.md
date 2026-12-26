**Changed**: `workspace::add` first calls the new `exclude::line_add`, which adds the workspace's line to `.git/info/exclude` unless it is there. A missing file is taken as empty, one that cannot be read is an error, and the new text is renamed into place.

## Testing

`a_line_is_added_after_the_ones_there`, `a_line_that_is_there_is_not_added_twice`, `a_missing_file_is_created` and `a_file_that_cannot_be_read_is_an_error_and_is_left_alone` in `src/exclude.rs`, and `workspace_add_excludes_the_notes` and `workspace_add_makes_nothing_when_the_notes_cannot_be_excluded` in `tests/workspace.rs` pass. Nothing else was run.

## Risk

A wrong line would hide files in every workspace, so the line names only the notes of its own workspace.

## How to revert

Revert the commit. The lines it added stay in `.git/info/exclude` and only hide the notes; delete them by hand to see the notes again.

## Defend this

- **Why `info/exclude`**: it is not committed, so the repository's own `.gitignore` is left alone.
- **Why the line goes in first**: a line with no workspace hides nothing, and a workspace with no line shows its notes.
