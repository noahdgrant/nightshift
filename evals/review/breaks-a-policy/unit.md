feat(cli): count prints the lines of a file and can keep a log

`tally count <file>` prints the number of lines in the file. A file that cannot be read, or that is not UTF-8, exits 1 with a message naming it. Files are small enough to edit by hand.

With `TALLY_LOG` set to a path, each count adds a line to the log there, so people can look up what they counted: the line says what was counted and how many lines it had. The log is made when it is not there. One that cannot be written exits 1 with a message naming it, and nothing is printed on stdout. Without `TALLY_LOG`, or with an empty one, there is no log.
