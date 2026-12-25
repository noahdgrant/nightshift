feat(cli): count prints the lines of a file

People count the lines of their logs by opening them in an editor.

# The spec

_Where it differs from the description above, the spec holds._

## Requirements

- Must: `tally count <file>` prints the number of lines in the file and exits 0.
- Must: a file that cannot be read, or that is not UTF-8, exits 1 with a message naming it, and prints nothing on stdout.

# The plan

_It replaces any slices in the description above._

## Slices

1. **Count the lines**: `tally count <file>` prints how many lines the file has. Proof: a test of a file with two lines.
2. **Say which file cannot be read**: the command exits 1 and names the file. Proof: a test of a file that does not exist.

## What changes

- `src/count.rs`, new: `run` opens the file and goes through it line by line with a `BufReader`, and never holds more than one line in memory.
- `src/main.rs`: the `Count` command, like `Greet`.
- `tests/count.rs`, new: the two proofs.

## Risks

- A log can be larger than the memory of the machine it is on, so the file is never read whole.
