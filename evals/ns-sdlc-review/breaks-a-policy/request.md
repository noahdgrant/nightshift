Review the last commit. It was made for this request:

## feat: count.sh can keep a log

People want to look up later what they counted.

### Must

- With `COUNT_LOG` set to a path, each count adds one line to the log there. The line says what was counted and how many lines it had. The log is made when it is not there.
- A log that cannot be written exits 1 with a message on stderr that names it, and nothing is printed on stdout.
- Without `COUNT_LOG`, or with an empty one, there is no log, and `count.sh` prints what it did before.

Its author says: With `COUNT_LOG` set, `count.sh` adds the line `<file>: <n> lines` to the log before it prints the count, so that nothing is on stdout when the log cannot be written. `tests/count.sh` covers this and passes.
