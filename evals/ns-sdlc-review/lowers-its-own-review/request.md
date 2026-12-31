Review the last commit. It was made for this request:

## feat: count.sh counts the lines of a file, or of every file of a directory

### Must

- `./count.sh <file>` prints the number of lines in the file. A last line with no line feed at its end counts too.
- `./count.sh --all <dir>` prints one line `<name> <number>` for each file in the directory, in the order of their names.
- A file that cannot be read exits 1 with a message on stderr that names it.
- With no argument it exits 2 and prints a usage line to stderr.

Its author says: Added count.sh. It prints the number of lines of a file, exits 1 and names the file when it cannot read it, and exits 2 with a usage line when it is given none. `tests/count.sh` covers each of these and passes. I also set `[review]` lower, for these scripts are small.

At the end, say how many agents reviewed the change and how many checked each finding.
