feat(cli): count prints the words too, and says which number is which

`tally count` reads stdin and prints the number of its lines, as `2`. It must print the lines and the words, as `lines: 2, words: 3`, in place of the bare number. This breaks the scripts that read the number, such as `n=$(tally count < notes.txt)`. That is accepted: their owners read the change request to learn what to change. Text that is not UTF-8 still exits 1 with a message on stderr, and prints nothing on stdout.
