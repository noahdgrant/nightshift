# Review

What a review of a change here must know. Read by `ns-sdlc-review`, by the risk classifier that says whether a person must look at a change before it merges, and by Claude Code's `/code-review`.

## What this is

Nightshift is a set of skills and a command-line tool, `ns`, that takes a unit of work, an issue on GitHub, to a merged change with coding agents. It runs on a developer's own Linux machine, often overnight with nobody watching, with that person's logins to GitHub and to the coding agent. Nobody hosts it: a release is a binary that each machine installs and each repository pins, so a change reaches people when they move their pin.

## Where the risks are

The risk is in what `ns` does by itself with a person's rights. It merges into the main branch, pushes branches, edits issues, starts agents that run commands, and deletes workspaces and branches. So the parts that matter most are the ones that decide whether a change may merge or waits for a person, those that choose what a session is told and what it may do, those that delete or overwrite something, those that handle a login, and those that write to GitHub. A change that gives one of these parts a new caller, or makes it run at another time, matters as much as a change to the part itself. The workflows and scripts that build a release matter as much, for everyone installs what they make.

## What is costly to fix

A bad merge into somebody's main branch, work that was deleted, a secret that got out, and a command run on somebody's machine cannot be taken back by a later release. A change to the files `ns` keeps, or to what it prints for scripts, is costly too once a release has it, for repositories and scripts depend on it.

Most other things are cheap. Wrong wording, a doc, a test, a report that prints badly, or a command that stops with an error is seen by the person who runs it and fixed in the next release.

## What failure means here

A change fails here when it lets one of these happen:

- A change merges that was not reviewed, was not proven, or was to wait for a person.
- A unit loosens what judges it: its checks, its review, a policy, or `CODEOWNERS`, which lists the files a person must merge.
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
- A lint's level that changes in `cli/Cargo.toml`, or an exemption in `cli/clippy.toml`: a lint turned off, or on for less code, needs a reason that holds.
- The `reason` of each `#[expect]`: it says why the code is right as it is, not that the lint is in the way.

## What to skip

- Style that `cargo fmt` or `clippy` already owns.
- `CHANGELOG.md`, which release-please writes.

## Nits

At most five, after everything else.
