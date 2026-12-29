fix: mill doctor in a linked worktree checks the main checkout

## What happens

In a linked git worktree, `mill doctor` reads the files of the main checkout. I set a repository up on a branch in a worktree, and doctor said that there was no `mill.toml` and no `AGENTS.md`.

## What should happen

It looks at the setup I am working on.

## How to reproduce it

Run `mill init` and then `mill doctor` in a linked worktree of a repository that is not set up.

## Impact

Everyone who sets a repository up without touching their own checkout.

## Evidence

`src/doctor.sh` goes to the main checkout on its first line of work, so the cause is known. `mill init` writes to the worktree it is run in.

## Since when

Unknown
