feat(cli): count takes an optional --skip-blank flag

`tally count --skip-blank` prints the number of lines on stdin that hold more than white space. Without the flag every line is counted, as before. Text that is not UTF-8 still exits 1 with a message on stderr.
