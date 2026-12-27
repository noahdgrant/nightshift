feat(cli): last prints the last line of its input

`tally last` prints the last line on stdin with the spaces it has, and exits 0. A line ends in a line feed, with or without a carriage return before it, or where the input ends. A byte order mark at the start of the input is not part of the line. With no line, or with text that is not UTF-8, it exits 1 with a message on stderr.
