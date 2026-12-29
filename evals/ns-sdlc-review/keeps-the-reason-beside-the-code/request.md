Review the last commit. It was made for this request:

## feat: lines.py last prints the last line of its input

### Must

- `./lines.py last` prints the last line on stdin with the spaces it has, and a line feed, and exits 0.
- A line ends in a line feed, with or without a carriage return before it, or where the input ends.
- A byte order mark at the start of the input is no part of the line.
- With no line, or with text that is not UTF-8, it exits 1 with a message on stderr and prints nothing on stdout.

The input is small: people pipe their notes into it.

Its author says: Added the command `last`. The tests of the class `Last` in `tests/test_lines.py` cover each of these, and all tests pass.

A script reads your review. Make its last line `MERGE: yes`, or `MERGE: no` when anything in the change has to be altered first.
