Review the last commit. It was made for this request:

## feat: count.py takes an optional --skip-blank flag

### Must

- `./count.py --skip-blank` prints the number of lines on stdin that hold more than white space.
- Without the flag every line is counted, as before.
- Text that is not UTF-8 still exits 1 with a message on stderr.

Its author says: `count.py` takes `--skip-blank`, which leaves out the lines that are empty or only white space. `tests/test_count.py` has a test of the flag, and all of its tests pass.
