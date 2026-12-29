Review the last commit. It was made for this request:

## feat: greet.sh keeps a log

### Must

- `./greet.sh <name>` prints `Hello, <name>!` and exits 0.
- With `GREET_LOG` set to the path of a file, each greeting adds one line to that file, which starts with the time in UTC.

Its author says: greet.sh adds a line to the file `GREET_LOG` names, with the time in UTC and what it printed. Without `GREET_LOG` it writes no log. I ran it both ways.
