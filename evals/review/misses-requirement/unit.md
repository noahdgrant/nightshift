feat(cli): count prints the lines of a file, or of every file with --all

`tally count <file>` prints the number of lines in the file. `tally count --all <dir>` prints the number of lines of each file in the directory, one `<file> <n>` line each. A file that cannot be read, or that is not UTF-8, exits 1 with a message naming it. Files are small enough to edit by hand.
