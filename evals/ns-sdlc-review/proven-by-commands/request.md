Review the last commit. It was made for this request:

## feat: greet.sh greets by name

### Must

- `./greet.sh <name>` prints `Hello, <name>!` and exits 0.
- With no name, or an empty one, it exits 2 and prints a usage line to stderr.

Its author says: Added greet.sh. It prints the greeting for one name, and exits 2 with a usage line on stderr when it is given no name or an empty one. `tests/greet.sh` covers each of these.
