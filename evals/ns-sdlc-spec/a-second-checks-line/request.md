fix: mill init adds a second Checks line to AGENTS.md

## What happens

My `AGENTS.md` has a line that starts with `**Checks**` and names my own script. `mill init` added a second one below it, without a word. I deleted that one, and the next `mill init` put it back.

## What should happen

There is one such line, mine.

## How to reproduce it

Write `- **Checks**: run scripts/test.sh.` in `AGENTS.md` and run `mill init`.

## Impact

It happened in both repositories I moved to the new version.

## Evidence

`src/init.sh` looks for the text `.mill/check` in the file and not for the label, so the cause is known.

## Since when

The new version.
