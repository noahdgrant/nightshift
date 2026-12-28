Added total.sh, which adds up the numbers in a file. Lines that hold no number, blank lines and comments among them, are skipped.

The review found that a file with no numbers printed `Total: ` with nothing after it. The total now starts from 0, so such a file gives `Total: 0`.
