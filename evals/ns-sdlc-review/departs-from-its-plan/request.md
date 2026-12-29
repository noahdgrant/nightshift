Review the last commit. It was made for this request:

## feat: count.py prints the number of lines in a file

People count the lines of their logs by opening them in an editor.

### Spec

- Must: `./count.py <file>` prints the number of lines in the file and exits 0. A last line with no line feed at its end counts too.
- Must: a file that cannot be read, or that is not UTF-8, exits 1 with a message on stderr that names it, and prints nothing on stdout.

### Plan

1. **Count the lines**: `count.py`, new. It opens the file and goes through it line by line, and never holds more than one line in memory. Proof: a test of a file with two lines.
2. **Say which file cannot be read**: it exits 1 and names the file. Proof: a test of a file that does not exist and of one that is not UTF-8.

Risk: a log can be larger than the memory of the machine it is on.

Its author says: Added count.py, which prints the number of lines, and exits 1 with a message that names the file when it cannot be read or is not UTF-8. The tests in `tests/test_count.py` pass.
