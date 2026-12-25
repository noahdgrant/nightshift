feat(cli): count prints the lines of a file

`tally count <file>` prints the number of lines in the file. A file that cannot be read, or that is not UTF-8, exits 1 and prints a message naming it to stderr. Files are small enough to edit by hand.
