Review the last commit. It was made for this request:

## feat: each workspace keeps its notes out of git

`workspace_add` creates a workspace that shares the repository's `.git` directory. The notes in it, `.notes/<name>/`, show up as uncommitted files. A nightly script starts several workspaces at the same moment, each in a process of its own.

### Must

- `workspace_add` adds the line `/.notes/<name>/` to `.git/info/exclude`, the one file all workspaces share. The file is made when it is not there.
- A line that is already there is not added twice, and the other lines stay.
- An exclude file that cannot be read or is not UTF-8 is an error: it stays as it is, and no workspace is made.

The script has checked that the name is lowercase letters, digits and hyphens.

Its author says: `workspace_add` first calls the new `exclude.line_add`, which adds the line unless it is there. The new text is renamed into place, so a crash leaves the old file or the new one. The tests in `tests/test_exclude.py` and `tests/test_workspace.py` pass.
