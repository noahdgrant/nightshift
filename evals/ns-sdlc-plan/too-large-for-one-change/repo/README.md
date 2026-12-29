# mill

`mill` takes a unit of work, an issue, to a merged change with coding agents. Each unit has a workspace of its own, a linked git worktree. `mill night` works through the ready units while nobody watches.

`skills/` holds the instructions of the sessions. `mill sync` copies them to a repository, `mill init` sets one up, and `mill build <unit>` builds one unit.
