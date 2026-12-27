feat(cli): check refuses input with too many lines

`tally check <max>` exits 0 when stdin has at most `<max>` lines. With more, or with text that is not UTF-8, it exits 1 with a message on stderr. It prints nothing on stdout. People want it for a git hook, so that a commit which makes their notes too long is refused.
