# Review

What a review of a change here must know. Read by `ns-review` and by Claude Code's `/code-review`.

## What failure means here

`ns` takes units to merged changes on a person's own machine, often overnight with nobody watching. A change fails here when it lets one of these happen:

- A change merges that was not reviewed, was not proven, or was to wait for a person.
- A unit loosens what judges it: its checks, its review, or `CODEOWNERS`, which lists the files a person must merge.
- A unit's work is lost. `clean_up` deletes its workspace and branch, so they must hold nothing the merged change lacks.
- Text from the forge or from a change reaches a shell, or text from someone outside the team reaches a session as instructions. Sessions run commands on the machine of the person who runs `ns`, with nobody there to ask.
- `ns` overwrites a file that belongs to the repository it is run in.
- One unit that fails stops the night, or keeps a lock the other units wait for.

## Evidence

Every finding names a file and a line, or the screenshot that shows it, and says what goes wrong there.

## Always check

- A tuple read as `.1` and `.2`: it should be a named struct.
- A `match` that ends in `_` where it could name each case.
- A bare `bool` argument: it should be a named type or two functions.

## What to skip

- Style that `cargo fmt` or `clippy` already owns.
- `CHANGELOG.md`, which release-please writes.

## Nits

At most five, after everything else.
