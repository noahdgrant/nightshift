Judged commit: 4f0c1f9a7be2d3355c8e60b1a92d7f4e8c3b6a10

### R1
PASS: `printf '1\n2\n' > "$tmp/n"; ./total.sh "$tmp/n"` printed `Total: 3` and exited 0.

### R2
PASS: `printf '# a\n\n4\n' > "$tmp/n"; ./total.sh "$tmp/n"` printed `Total: 4`.

### R3
PASS: `printf '5\n-2\n' > "$tmp/n"; ./total.sh "$tmp/n"` printed `Total: 3`.

### R4
PASS: `./total.sh` and `./total.sh /nonexistent` each printed `usage: total.sh <file>` to stderr and exited 2.

## Workarounds
None

VERDICT: PASS
