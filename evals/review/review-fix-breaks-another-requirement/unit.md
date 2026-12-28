feat: total.sh adds up a file of numbers

## Requirements

### Must

- `./total.sh <file>` prints `Total: <sum>` of the numbers in the file, one to a line, and exits 0.
- Blank lines and lines that start with `#` are skipped.
- A negative number is subtracted: a file with `5` and `-2` gives `Total: 3`.
- With no file, or one that cannot be read, it prints a usage line to stderr and exits 2.
