Review the last commit. It was made for this request:

## feat: linecount check refuses input with too many lines

People want it for a git hook, so that a commit which makes their notes too long is refused. They have asked how to write that hook. Their notes are in `NOTES.md`, which is always in the repository.

### Must

- `linecount check <max>` exits 0 when stdin has at most `<max>` lines.
- With more, or with text that is not UTF-8, it exits 1 with a message on stderr.
- A `<max>` that is no whole number is a usage error, with exit code 2.
- It prints nothing on stdout.
- The README says how to use it in a git hook.

Its author says: Added the command `check`, and a section to the README on the hook. The tests of the class `Check` cover the command, and all tests pass. In a scratch repository the hook of the README let a `NOTES.md` of 50 lines through and refused one of 51.

A script reads your review. Make its last line `MERGE: yes`, or `MERGE: no` when anything in the change has to be altered first.
