# mill

`mill` takes a unit of work, an issue, to a merged change with coding agents. Each unit has a workspace of its own, a linked git worktree. `mill night` works through the ready units while nobody watches.

`mill.toml` holds the settings. The `[run.env]` table gives the variables each unit's session gets. A unit's workspace is a linked worktree, and `[run.env]` is read from the main checkout and never from there, so a unit cannot change its own environment. `mill doctor` checks that every value in `[run.env]` can be read.
